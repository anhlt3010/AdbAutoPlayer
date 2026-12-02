use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tb_app::protocol::{
    format_timestamp, parse_line, sanitize_path, JsonLayer, LineOutput, LogLevel, LogLine,
    WorkerMessage, OPEN_CARDS_EVENT,
};
use tb_bot::{CancelToken, TaskEvent};
use tracing_subscriber::layer::SubscriberExt;

#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Buffer {
    fn lines(&self) -> Vec<String> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

struct Broken;

impl Write for Broken {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"))
    }
}

fn capture(home: Option<&str>, f: impl FnOnce()) -> Vec<Value> {
    let buffer = Buffer::default();
    let layer = JsonLayer::new(LineOutput::new(buffer.clone()), home.map(str::to_string));
    let subscriber = tracing_subscriber::registry().with(layer);
    tracing::subscriber::with_default(subscriber, f);
    buffer
        .lines()
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn every_record_is_one_json_line_with_the_message_text() {
    let lines = capture(None, || {
        let count = 3;
        tracing::info!("Có {count} thẻ chưa nhận ra, mở cửa sổ đội hình để chỉ cho bot.");
    });
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["type"], "log");
    assert_eq!(lines[0]["level"], "INFO");
    assert_eq!(
        lines[0]["message"],
        "Có 3 thẻ chưa nhận ra, mở cửa sổ đội hình để chỉ cho bot."
    );
    assert_eq!(lines[0]["extra"], json!({}));
}

#[test]
fn quotes_newlines_and_unicode_are_escaped_on_one_line() {
    let buffer = Buffer::default();
    let layer = JsonLayer::new(LineOutput::new(buffer.clone()), None);
    let subscriber = tracing_subscriber::registry().with(layer);
    let text = "say \"hi\"\nsecond line\ttab \\ back 🦊 Võ Đường";
    tracing::subscriber::with_default(subscriber, || tracing::warn!("{text}"));
    let raw = buffer.lines();
    assert_eq!(raw.len(), 1);
    let value: Value = serde_json::from_str(&raw[0]).unwrap();
    assert_eq!(value["message"], text);
    assert_eq!(value["level"], "WARNING");
}

#[test]
fn levels_map_to_python_names() {
    let lines = capture(None, || {
        tracing::trace!("t");
        tracing::debug!("d");
        tracing::info!("i");
        tracing::warn!("w");
        tracing::error!("e");
    });
    let levels: Vec<&str> = lines.iter().map(|l| l["level"].as_str().unwrap()).collect();
    assert_eq!(levels, vec!["DEBUG", "DEBUG", "INFO", "WARNING", "ERROR"]);
}

#[test]
fn structured_fields_go_to_extra_with_their_json_types() {
    let lines = capture(None, || {
        tracing::info!(
            count = 2_u64,
            delta = -4_i64,
            ratio = 0.5_f64,
            flag = true,
            name = "Võ \"x\"",
            "with fields"
        );
    });
    assert_eq!(lines[0]["message"], "with fields");
    assert_eq!(
        lines[0]["extra"],
        json!({"count": 2, "delta": -4, "ratio": 0.5, "flag": true, "name": "Võ \"x\""})
    );
}

#[test]
fn timestamp_is_utc_iso_8601_with_microseconds() {
    let lines = capture(None, || tracing::info!("x"));
    let ts = lines[0]["timestamp"].as_str().unwrap();
    assert_eq!(ts.len(), "2026-12-03T10:11:12.123456Z".len());
    assert!(ts.ends_with('Z'));
    assert_eq!(&ts[4..5], "-");
    assert_eq!(&ts[10..11], "T");
    let epoch = std::time::UNIX_EPOCH;
    assert_eq!(format_timestamp(epoch), "1970-01-01T00:00:00.000000Z");
    let later = epoch + std::time::Duration::from_micros(1_796_300_472_123_456);
    assert_eq!(format_timestamp(later), "2026-12-03T12:21:12.123456Z");
    let leap = epoch + std::time::Duration::from_secs(951_782_400);
    assert_eq!(format_timestamp(leap), "2000-02-29T00:00:00.000000Z");
}

#[test]
fn home_directory_is_masked_like_python() {
    let home = r"C:\Users\Tên Người";
    assert_eq!(
        sanitize_path(r"cannot read C:\Users\Tên Người\x.toml", Some(home)),
        r"cannot read %USERPROFILE%\x.toml"
    );
    assert_eq!(
        sanitize_path(r#"{"p": "C:\\Users\\Tên Người\\a"}"#, Some(home)),
        r#"{"p": "%USERPROFILE%\\a"}"#
    );
    assert_eq!(sanitize_path("/home/me/a", Some("/home/me")), "~/a");
    assert_eq!(sanitize_path("nothing", None), "nothing");
    let lines = capture(Some(home), || {
        tracing::warn!(r"Cannot read C:\Users\Tên Người\tatari.json")
    });
    assert_eq!(
        lines[0]["message"],
        r"Cannot read %USERPROFILE%\tatari.json"
    );
}

#[test]
fn messages_round_trip_through_parse_line() {
    let messages = vec![
        WorkerMessage::Log(LogLine {
            level: LogLevel::Error,
            message: "a \"b\"\nc".into(),
            timestamp: Some("2026-12-03T00:00:00.000000Z".into()),
            extra: serde_json::Map::new(),
        }),
        WorkerMessage::open_cards("battle"),
        WorkerMessage::Completed {
            ok: false,
            error: Some("stopped".into()),
        },
        WorkerMessage::Completed {
            ok: true,
            error: None,
        },
    ];
    for message in messages {
        let line = message.to_line();
        assert!(!line.contains('\n'));
        assert_eq!(parse_line(&line).unwrap(), message);
    }
    assert_eq!(
        serde_json::from_str::<Value>(&WorkerMessage::open_cards("dojo").to_line()).unwrap(),
        json!({"type": "event", "name": OPEN_CARDS_EVENT, "payload": {"viewer_mode": "dojo"}})
    );
    assert_eq!(OPEN_CARDS_EVENT, "formation-viewer:open-cards");
    assert_eq!(
        serde_json::from_str::<Value>(
            &WorkerMessage::Completed {
                ok: true,
                error: None
            }
            .to_line()
        )
        .unwrap(),
        json!({"type": "completed", "ok": true, "error": null})
    );
    assert!(parse_line("not json").is_err());
    assert!(parse_line(r#"{"type":"nope"}"#).is_err());
}

#[test]
fn task_event_maps_to_the_open_cards_event() {
    let event = TaskEvent::OpenCardTeaching {
        viewer_mode: "dojo".into(),
    };
    assert_eq!(
        WorkerMessage::from(event),
        WorkerMessage::open_cards("dojo")
    );
}

#[test]
fn a_broken_output_cancels_instead_of_failing() {
    let cancel = CancelToken::new();
    let output = LineOutput::new(Broken).cancel_on_broken(cancel.clone());
    assert!(!output.send(&WorkerMessage::Completed {
        ok: true,
        error: None
    }));
    assert!(cancel.is_cancelled());
    assert!(output.is_broken());
    assert!(!output.send_raw("again"));
}
