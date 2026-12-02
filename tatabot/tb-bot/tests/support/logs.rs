use std::cell::RefCell;
use std::fmt::Debug;
use std::io::Write;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, Once};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::fmt::writer::MakeWriterExt;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

#[derive(Clone, Default)]
pub struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl LogBuffer {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

#[derive(Clone, Default)]
pub struct Records(Arc<Mutex<Vec<(Level, String)>>>);

impl Records {
    pub fn all(&self) -> Vec<(Level, String)> {
        self.0.lock().unwrap().clone()
    }
}

thread_local! {
    static TEXT_SINKS: RefCell<Vec<LogBuffer>> = const { RefCell::new(Vec::new()) };
    static RECORD_SINKS: RefCell<Vec<Records>> = const { RefCell::new(Vec::new()) };
}

struct ThreadText;

impl Write for ThreadText {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        TEXT_SINKS.with(|sinks| {
            if let Some(sink) = sinks.borrow_mut().last_mut() {
                sink.write_all(buf)?;
            }
            Ok(buf.len())
        })
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct ThreadWriter;

impl<'a> MakeWriter<'a> for ThreadWriter {
    type Writer = ThreadText;

    fn make_writer(&'a self) -> Self::Writer {
        ThreadText
    }
}

struct MessageVisitor(String);

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.0 = value.to_string();
        }
    }
}

struct RecordLayer;

impl<S: Subscriber> Layer<S> for RecordLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        RECORD_SINKS.with(|sinks| {
            if let Some(sink) = sinks.borrow().last() {
                let mut visitor = MessageVisitor(String::new());
                event.record(&mut visitor);
                sink.0
                    .lock()
                    .unwrap()
                    .push((*event.metadata().level(), visitor.0));
            }
        });
    }
}

fn install() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let subscriber = tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(ThreadWriter.with_max_level(Level::DEBUG)),
            )
            .with(RecordLayer);
        tracing::subscriber::set_global_default(subscriber)
            .expect("another global tracing subscriber is installed");
    });
    tracing::callsite::rebuild_interest_cache();
}

pub struct TextGuard(PhantomData<*const ()>);

impl Drop for TextGuard {
    fn drop(&mut self) {
        TEXT_SINKS.with(|sinks| {
            sinks.borrow_mut().pop();
        });
    }
}

pub fn capture_logs() -> (LogBuffer, TextGuard) {
    install();
    let buffer = LogBuffer::default();
    TEXT_SINKS.with(|sinks| sinks.borrow_mut().push(buffer.clone()));
    (buffer, TextGuard(PhantomData))
}

struct RecordGuard;

impl Drop for RecordGuard {
    fn drop(&mut self) {
        RECORD_SINKS.with(|sinks| {
            sinks.borrow_mut().pop();
        });
    }
}

pub fn capture_records<T>(f: impl FnOnce() -> T) -> (T, Records) {
    install();
    let records = Records::default();
    RECORD_SINKS.with(|sinks| sinks.borrow_mut().push(records.clone()));
    let guard = RecordGuard;
    let value = f();
    drop(guard);
    (value, records)
}
