use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::json;
use tb_app::protocol::{LogLevel, LogLine, OPEN_CARDS_EVENT};
use tb_app::{Runner, RunnerConfig, RunnerError, RunnerEvent, RuntimePaths};

const WAIT: Duration = Duration::from_secs(30);

struct Rig {
    _dir: tempfile::TempDir,
    config_dir: PathBuf,
    runner: Runner,
    events: Receiver<RunnerEvent>,
    seen: Vec<RunnerEvent>,
}

fn rig_with(grace: Duration, setup: impl FnOnce(&Path)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("config");
    setup(&config_dir);
    let paths = RuntimePaths::from_app_dir(dir.path().join("app")).with_config_dir(&config_dir);
    let mut config = RunnerConfig::new(env!("CARGO_BIN_EXE_tatabot"), paths);
    config.grace = grace;
    let runner = Runner::new(config);
    let events = runner.events().unwrap();
    assert!(runner.events().is_none());
    Rig {
        _dir: dir,
        config_dir,
        runner,
        events,
        seen: Vec::new(),
    }
}

fn rig() -> Rig {
    rig_with(Duration::from_millis(1000), |_| {})
}

impl Rig {
    fn seen_or_until(
        &mut self,
        what: &str,
        mut done: impl FnMut(&RunnerEvent) -> bool,
    ) -> RunnerEvent {
        if let Some(event) = self.seen.iter().find(|e| done(e)) {
            return event.clone();
        }
        self.until(what, done)
    }

    fn until(&mut self, what: &str, mut done: impl FnMut(&RunnerEvent) -> bool) -> RunnerEvent {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) => {
                    self.seen.push(event.clone());
                    if done(&event) {
                        return event;
                    }
                }
                Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                    panic!("no {what} within {WAIT:?}; seen: {:#?}", self.seen)
                }
            }
        }
    }

    fn completed(&mut self, profile: u32) -> (bool, Option<String>) {
        match self.seen_or_until(
            "completed",
            |e| matches!(e, RunnerEvent::Completed { profile: p, .. } if *p == profile),
        ) {
            RunnerEvent::Completed { ok, error, .. } => (ok, error),
            _ => unreachable!(),
        }
    }

    fn log_containing(&mut self, profile: u32, text: &str) -> LogLine {
        match self.seen_or_until(text, |e| {
            matches!(e, RunnerEvent::Log { profile: p, line } if *p == profile && line.message.contains(text))
        }) {
            RunnerEvent::Log { line, .. } => line,
            _ => unreachable!(),
        }
    }

    fn quiet_for(&mut self, duration: Duration) -> Vec<RunnerEvent> {
        let deadline = Instant::now() + duration;
        let mut more = Vec::new();
        while let Ok(event) = self
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            self.seen.push(event.clone());
            more.push(event);
        }
        more
    }

    fn logs(&self, profile: u32) -> Vec<LogLine> {
        self.seen
            .iter()
            .filter_map(|e| match e {
                RunnerEvent::Log { profile: p, line } if *p == profile => Some(line.clone()),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn log_lines_roundtrip() {
    let mut r = rig();
    r.runner.start(0, "selftest-log").unwrap();
    assert_eq!(r.completed(0), (true, None));
    r.until("all completed", |e| *e == RunnerEvent::AllCompleted);
    let logs = r.logs(0);
    let start = &logs[0];
    assert_eq!(start.level, LogLevel::Info);
    assert!(
        start.message.starts_with(&format!(
            "Tatabot {} worker started: profile 0, task selftest-log",
            env!("CARGO_PKG_VERSION")
        )),
        "{}",
        start.message
    );
    let expected = [
        (LogLevel::Debug, "selftest debug"),
        (
            LogLevel::Info,
            "selftest info: Có 2 thẻ chưa nhận ra \"quoted\"",
        ),
        (LogLevel::Warning, "selftest warning\nsecond line"),
        (LogLevel::Error, "selftest error 🦊"),
        (LogLevel::Info, "selftest fields"),
    ];
    let got: Vec<(LogLevel, &str)> = logs
        .iter()
        .filter(|l| l.message.starts_with("selftest ") && !l.message.starts_with("selftest:"))
        .map(|l| (l.level, l.message.as_str()))
        .collect();
    assert_eq!(got, expected);
    let fields = logs
        .iter()
        .find(|l| l.message == "selftest fields")
        .unwrap();
    assert_eq!(fields.extra.get("count"), Some(&json!(7)));
    assert!(fields.timestamp.as_deref().unwrap().ends_with('Z'));
    let event = r
        .seen
        .iter()
        .find_map(|e| match e {
            RunnerEvent::Event {
                profile,
                name,
                payload,
            } => Some((*profile, name.clone(), payload.clone())),
            _ => None,
        })
        .expect("open-cards event");
    assert_eq!(
        event,
        (
            0,
            OPEN_CARDS_EVENT.to_string(),
            json!({"viewer_mode": "dojo"})
        )
    );
    let completed_at = r
        .seen
        .iter()
        .position(|e| matches!(e, RunnerEvent::Completed { .. }))
        .unwrap();
    let event_at = r
        .seen
        .iter()
        .position(|e| matches!(e, RunnerEvent::Event { .. }))
        .unwrap();
    assert!(event_at < completed_at);
    assert!(!r.runner.is_running(0));
}

#[test]
fn stop_kills_worker_fast() {
    let mut r = rig();
    r.runner.start(3, "selftest-sleep").unwrap();
    r.log_containing(3, "selftest sleeping");
    assert!(r.runner.is_running(3));
    let started = Instant::now();
    assert!(r.runner.stop(3));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    let (ok, error) = r.completed(3);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(!ok);
    assert_eq!(error.as_deref(), Some("stopped"));
    assert!(!r.runner.is_running(3));
    assert!(r.logs(3).iter().any(|l| l.message == "Stopping Task"));
    let more = r.quiet_for(Duration::from_millis(300));
    assert!(!more.contains(&RunnerEvent::AllCompleted), "{more:?}");
    assert!(!r.runner.stop(3));
}

#[test]
fn hung_worker_ignoring_stop_is_killed() {
    let mut r = rig_with(Duration::from_millis(400), |_| {});
    r.runner.start(1, "selftest-hang").unwrap();
    r.log_containing(1, "selftest hanging");
    let started = Instant::now();
    assert!(r.runner.stop(1));
    let (ok, error) = r.completed(1);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(!ok);
    assert_eq!(error.as_deref(), Some("stopped"));
}

#[test]
fn crash_retried_twice_then_reported() {
    let mut r = rig();
    r.runner.start(2, "selftest-crash").unwrap();
    let (ok, error) = r.completed(2);
    assert!(!ok);
    assert!(error.unwrap().contains("STATUS_ACCESS_VIOLATION"));
    let logs = r.logs(2);
    let starts = logs
        .iter()
        .filter(|l| l.message.contains("worker started"))
        .count();
    assert_eq!(starts, 3);
    let retries: Vec<&str> = logs
        .iter()
        .filter(|l| l.level == LogLevel::Warning && l.message.contains("Retrying"))
        .map(|l| l.message.as_str())
        .collect();
    assert_eq!(
        retries,
        vec![
            "Task process crashed with STATUS_ACCESS_VIOLATION (0xC0000005) - this is usually \
             a transient GPU/driver init race. Retrying (2/3)...",
            "Task process crashed with STATUS_ACCESS_VIOLATION (0xC0000005) - this is usually \
             a transient GPU/driver init race. Retrying (3/3)...",
        ]
    );
    assert!(logs
        .iter()
        .any(|l| l.level == LogLevel::Error && l.message.contains("STATUS_ACCESS_VIOLATION")));
    r.until("all completed", |e| *e == RunnerEvent::AllCompleted);
}

#[test]
fn other_nonzero_exit_is_reported_without_retry() {
    let mut r = rig();
    r.runner.start(0, "selftest-exit3").unwrap();
    let (ok, error) = r.completed(0);
    assert!(!ok);
    assert!(error.unwrap().contains("exit code 3"));
    let starts = r
        .logs(0)
        .iter()
        .filter(|l| l.message.contains("worker started"))
        .count();
    assert_eq!(starts, 1);
}

#[test]
fn exit_zero_without_completed_line_is_ok() {
    let mut r = rig();
    r.runner.start(0, "selftest-exit0").unwrap();
    assert_eq!(r.completed(0), (true, None));
}

#[test]
fn failing_task_reports_its_error() {
    let mut r = rig();
    r.runner.start(0, "selftest-fail").unwrap();
    let (ok, error) = r.completed(0);
    assert!(!ok);
    assert_eq!(error.as_deref(), Some("selftest failure"));
    assert!(r
        .logs(0)
        .iter()
        .any(|l| l.level == LogLevel::Error && l.message == "selftest failure"));
}

#[test]
fn unknown_task_is_reported_as_failed() {
    let mut r = rig();
    r.runner.start(0, "no_such_task").unwrap();
    let (ok, error) = r.completed(0);
    assert!(!ok);
    assert!(error.unwrap().contains("no_such_task"));
}

#[test]
fn second_start_on_a_busy_profile_is_refused() {
    let mut r = rig();
    r.runner.start(1, "selftest-sleep").unwrap();
    r.log_containing(1, "selftest sleeping");
    match r.runner.start(1, "selftest-log") {
        Err(RunnerError::AlreadyRunning(1)) => {}
        other => panic!("expected AlreadyRunning, got {other:?}"),
    }
    let warning = r.log_containing(1, "Task is already running!");
    assert_eq!(warning.level, LogLevel::Warning);
    r.runner.start(2, "selftest-log").unwrap();
    assert_eq!(r.completed(2), (true, None));
    assert!(r.runner.stop(1));
    assert!(!r.completed(1).0);
}

#[test]
fn malformed_stdout_line_is_ignored_with_a_warning() {
    let mut r = rig();
    r.runner.start(0, "selftest-garbage").unwrap();
    assert_eq!(r.completed(0), (true, None));
    let warning = r
        .logs(0)
        .into_iter()
        .find(|l| l.message.contains("this is not json"))
        .expect("warning about the malformed line");
    assert_eq!(warning.level, LogLevel::Warning);
    assert!(r
        .logs(0)
        .iter()
        .any(|l| l.message == "selftest after garbage"));
}

#[test]
fn settings_fallback_warns_and_still_runs() {
    let mut r = rig_with(Duration::from_millis(1000), |config| {
        let dir = config.join("5");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("ClashOfCritters.toml"),
            "[rally]\npoll_seconds = 61\n",
        )
        .unwrap();
        fs::write(dir.join("ADB.toml"), "[device\nid = \n").unwrap();
    });
    r.runner.start(5, "selftest-log").unwrap();
    assert_eq!(r.completed(5), (true, None));
    let logs = r.logs(5);
    let coc = logs
        .iter()
        .find(|l| l.message.contains("rally.poll_seconds = 61"))
        .expect("warning naming the field");
    assert_eq!(coc.level, LogLevel::Warning);
    assert!(coc.message.contains("using default"), "{}", coc.message);
    assert!(logs.iter().any(|l| l.level == LogLevel::Warning
        && l.message.contains("ADB.toml")
        && l.message.contains("using default")));
    assert!(logs
        .iter()
        .any(|l| l.message == "selftest: rally.poll_seconds = 2"));
    let kept = fs::read_to_string(r.config_dir.join("5").join("ClashOfCritters.toml")).unwrap();
    assert_eq!(kept, "[rally]\npoll_seconds = 61\n");
}

#[test]
fn four_profiles_run_concurrently_with_separate_settings() {
    let mut r = rig_with(Duration::from_millis(1000), |config| {
        for profile in 0..4_u32 {
            let dir = config.join(profile.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("ClashOfCritters.toml"),
                format!("[rally]\npoll_seconds = {}\n", profile + 10),
            )
            .unwrap();
        }
    });
    for profile in 0..4_u32 {
        r.runner.start(profile, "selftest-sleep").unwrap();
    }
    for profile in 0..4_u32 {
        r.log_containing(profile, "selftest sleeping");
    }
    let mut running = r.runner.running();
    running.sort_unstable();
    assert_eq!(running, vec![0, 1, 2, 3]);
    for profile in 0..4_u32 {
        let expected = format!("selftest: rally.poll_seconds = {}", profile + 10);
        assert!(
            r.logs(profile).iter().any(|l| l.message == expected),
            "profile {profile}"
        );
    }
    let started = Instant::now();
    r.runner.stop_all();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    for profile in 0..4_u32 {
        assert!(!r.completed(profile).0);
    }
    assert!(r.runner.running().is_empty());
    let mut top: Vec<String> = fs::read_dir(&r.config_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    top.sort();
    assert_eq!(top, vec!["0", "1", "2", "3"]);
    for profile in 0..4_u32 {
        let dir = r.config_dir.join(profile.to_string());
        let mut files: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        files.sort();
        assert_eq!(
            files,
            vec!["ADB.toml", "ClashOfCritters.toml", "selftest-marker.txt"]
        );
        assert_eq!(
            fs::read_to_string(dir.join("selftest-marker.txt")).unwrap(),
            profile.to_string()
        );
    }
}

#[test]
fn dropping_the_runner_stops_its_workers() {
    let mut r = rig();
    r.runner.start(0, "selftest-sleep").unwrap();
    r.log_containing(0, "selftest sleeping");
    let Rig { runner, events, .. } = r;
    let started = Instant::now();
    drop(runner);
    assert!(started.elapsed() < Duration::from_secs(3));
    let got: Vec<RunnerEvent> = events.try_iter().collect();
    assert!(got.iter().any(|e| matches!(
        e,
        RunnerEvent::Completed {
            profile: 0,
            ok: false,
            ..
        }
    )));
}

#[test]
fn panicking_task_is_reported_as_failed() {
    let mut r = rig();
    r.runner.start(0, "selftest-panic").unwrap();
    let (ok, error) = r.completed(0);
    assert!(!ok);
    assert_eq!(error.as_deref(), Some("panic: selftest panic"));
    assert!(r
        .logs(0)
        .iter()
        .any(|l| l.level == LogLevel::Error && l.message == "panic: selftest panic"));
}

fn closed_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

#[test]
fn adb_failure_ends_only_that_profile() {
    let port = closed_port();
    let mut r = rig_with(Duration::from_millis(1000), |config| {
        let dir = config.join("0");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("ADB.toml"),
            format!(
                "[device]
id = \"127.0.0.1:16416\"

[advanced]
adb_port = {port}
"
            ),
        )
        .unwrap();
    });
    r.runner.start(1, "selftest-sleep").unwrap();
    r.log_containing(1, "selftest sleeping");
    r.runner.start(0, "auto_rally").unwrap();
    let (ok, error) = r.completed(0);
    assert!(!ok);
    let error = error.unwrap();
    assert!(error.contains(&format!("127.0.0.1:{port}")), "{error}");
    assert!(r
        .logs(0)
        .iter()
        .any(|l| l.level == LogLevel::Error && l.message == error));
    assert!(r.runner.is_running(1));
    assert_eq!(r.runner.running(), vec![1]);
    assert!(r.runner.stop(1));
    assert!(!r.completed(1).0);
}

#[test]
fn malformed_adb_settings_fail_the_task_without_choosing_a_device() {
    let mut r = rig_with(Duration::from_millis(1000), |config| {
        let dir = config.join("2");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("ADB.toml"),
            "[device
id = 
",
        )
        .unwrap();
    });
    r.runner.start(2, "auto_battle").unwrap();
    let (ok, error) = r.completed(2);
    assert!(!ok);
    let error = error.unwrap();
    assert!(
        error.contains("ADB settings of this profile cannot be read"),
        "{error}"
    );
    assert!(!error.contains("adb server"), "{error}");
    let logs = r.logs(2);
    assert!(logs
        .iter()
        .any(|l| l.level == LogLevel::Warning && l.message.contains("ADB.toml")));
    assert!(!logs.iter().any(|l| l.message.contains("using device")));
}
