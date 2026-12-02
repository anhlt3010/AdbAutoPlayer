mod support;

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tb_adb::DeviceInfo;
use tb_app::protocol::{parse_line, WorkerMessage};
use tb_app::protocol::{JsonLayer, LineOutput, LogLevel};
use tb_app::worker::{check_adb_settings, choose_serial, fallback_allowed, load_settings, TASKS};
use tb_app::RuntimePaths;
use tb_settings::AdbSettings;

const EXE: &str = env!("CARGO_BIN_EXE_tatabot");

fn exe_dir() -> PathBuf {
    Path::new(EXE).parent().unwrap().to_path_buf()
}

fn wait_exit(child: &mut std::process::Child, limit: Duration) -> std::process::ExitStatus {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("worker still running after {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn worker_never_reads_the_current_directory() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    fs::write(cwd.join("ADB.toml"), "not toml [").unwrap();
    fs::create_dir_all(cwd.join("0")).unwrap();
    fs::write(
        cwd.join("0").join("ClashOfCritters.toml"),
        "[rally]\npoll_seconds = 61\n",
    )
    .unwrap();
    let config = dir.path().join("config");
    let output = Command::new(EXE)
        .args([
            "--worker",
            "--profile",
            "0",
            "--task",
            "selftest-log",
            "--config-dir",
        ])
        .arg(&config)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let messages: Vec<WorkerMessage> = text.lines().map(|l| parse_line(l).unwrap()).collect();
    assert_eq!(
        messages.last(),
        Some(&WorkerMessage::Completed {
            ok: true,
            error: None
        })
    );
    let logs: Vec<String> = messages
        .iter()
        .filter_map(|m| match m {
            WorkerMessage::Log(l) => Some(l.message.clone()),
            _ => None,
        })
        .collect();
    assert!(logs.iter().any(|m| m == "selftest: rally.poll_seconds = 2"));
    assert!(
        !logs.iter().any(|m| m.contains("using default")),
        "{logs:?}"
    );
    let templates = exe_dir().join("templates");
    let expected = format!("selftest: templates={}", templates.display());
    assert!(logs.iter().any(|m| m == &expected), "{logs:?}");
    let mut left: Vec<String> = fs::read_dir(&cwd)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, vec!["0", "ADB.toml"]);
    assert!(config.join("0").join("ADB.toml").is_file());
}

#[test]
fn worker_with_a_closed_stdout_does_not_hang() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(EXE)
        .args([
            "--worker",
            "--profile",
            "0",
            "--task",
            "selftest-sleep",
            "--config-dir",
        ])
        .arg(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let status = wait_exit(&mut child, Duration::from_secs(10));
    assert!(!status.success());
    drop(child.stdin.take());
}

#[test]
fn closing_stdin_cancels_the_task() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(EXE)
        .args([
            "--worker",
            "--profile",
            "0",
            "--task",
            "selftest-sleep",
            "--config-dir",
        ])
        .arg(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        stdout.read_to_string(&mut text).unwrap();
        text
    });
    std::thread::sleep(Duration::from_millis(300));
    drop(child.stdin.take());
    let status = wait_exit(&mut child, Duration::from_secs(5));
    assert_eq!(status.code(), Some(1));
    let text = reader.join().unwrap();
    let last = parse_line(text.lines().last().unwrap()).unwrap();
    assert_eq!(
        last,
        WorkerMessage::Completed {
            ok: false,
            error: Some("stopped".into())
        }
    );
}

#[test]
fn without_worker_flag_the_app_is_not_implemented_yet() {
    let output = Command::new(EXE).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("not implemented yet"));
    assert!(output.stdout.is_empty());
}

#[test]
fn bad_arguments_are_a_usage_error_on_stderr() {
    for args in [
        vec!["--worker", "--task", "auto_battle"],
        vec!["--worker", "--profile", "x", "--task", "auto_battle"],
        vec!["--worker", "--profile", "0"],
        vec![
            "--worker",
            "--profile",
            "0",
            "--task",
            "auto_battle",
            "--bogus",
        ],
    ] {
        let output = Command::new(EXE).args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(!output.stderr.is_empty(), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn task_names_are_the_python_command_ids() {
    assert_eq!(TASKS, ["auto_battle", "auto_rally"]);
}

#[test]
fn runtime_paths_are_relative_to_the_app_dir() {
    let app = Path::new("C:/Apps/Tatabot");
    let paths = RuntimePaths::from_app_dir(app);
    assert_eq!(paths.app_dir, app);
    assert_eq!(paths.config_dir, app.join("config"));
    assert_eq!(paths.templates_dir, app.join("templates"));
    assert_eq!(paths.models_dir, app.join("models"));
    assert_eq!(paths.data_dir, app.join("data"));
    assert_eq!(paths.adb_bin_dir, app.join("binaries"));
    assert_eq!(paths.profile_dir(3), app.join("config").join("3"));
    let moved = paths
        .clone()
        .with_config_dir("D:/cfg")
        .with_resource_dir("E:/res");
    assert_eq!(moved.config_dir, Path::new("D:/cfg"));
    assert_eq!(moved.templates_dir, Path::new("E:/res").join("templates"));
    assert_eq!(moved.adb_bin_dir, Path::new("E:/res").join("binaries"));
    let current = RuntimePaths::from_current_exe().unwrap();
    assert!(current.app_dir.is_absolute());
    assert_ne!(current.app_dir, std::env::current_dir().unwrap().join("."));
}

fn device(serial: &str, state: &str) -> DeviceInfo {
    DeviceInfo {
        serial: serial.into(),
        state: state.into(),
    }
}

fn adb(id: &str, auto: bool) -> AdbSettings {
    let mut settings = AdbSettings::default();
    settings.device.id = id.into();
    settings.advanced.auto_resolve_device = auto;
    settings
}

#[test]
fn configured_device_wins_when_it_is_online() {
    let devices = [
        device("emulator-5554", "device"),
        device("127.0.0.1:16416", "device"),
    ];
    assert_eq!(
        choose_serial(&adb("127.0.0.1:16416", true), &devices).unwrap(),
        "127.0.0.1:16416"
    );
}

#[test]
fn missing_device_without_auto_resolve_names_the_online_ones() {
    let devices = [
        device("emulator-5554", "device"),
        device("127.0.0.1:5557", "offline"),
    ];
    let err = choose_serial(&adb("127.0.0.1:16416", false), &devices).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("Device '127.0.0.1:16416' not found."),
        "{text}"
    );
    assert!(text.contains("Online devices: emulator-5554."), "{text}");
    let err = choose_serial(&adb("127.0.0.1:5555", false), &[]).unwrap_err();
    assert!(err.to_string().contains("Online devices: None."));
}

#[test]
fn absent_non_default_id_never_rebinds_to_another_emulator() {
    let devices = [
        device("127.0.0.1:5555", "device"),
        device("127.0.0.1:7555", "device"),
    ];
    let err = choose_serial(&adb("127.0.0.1:16416", true), &devices).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("'127.0.0.1:16416'"), "{text}");
    assert!(
        text.contains("Online devices: 127.0.0.1:5555, 127.0.0.1:7555."),
        "{text}"
    );
    let one = [device("127.0.0.1:16384", "device")];
    assert!(choose_serial(&adb("127.0.0.1:16416", true), &one).is_err());
    assert!(!fallback_allowed(&adb("127.0.0.1:16416", true)));
    assert!(fallback_allowed(&adb("127.0.0.1:5555", true)));
    assert!(fallback_allowed(&adb("", true)));
    assert!(!fallback_allowed(&adb("", false)));
}

fn capture_warnings(f: impl FnOnce()) -> Vec<(LogLevel, String)> {
    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);
    impl Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let buffer = Buffer::default();
    let layer = JsonLayer::new(LineOutput::new(buffer.clone()), None);
    support::with_layer(layer, f);
    let text = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    text.lines()
        .filter_map(|l| match parse_line(l).unwrap() {
            WorkerMessage::Log(line) => Some((line.level, line.message)),
            _ => None,
        })
        .collect()
}

#[test]
fn default_or_empty_id_falls_back_with_a_warning_naming_both_ids() {
    let only = [device("127.0.0.1:16384", "device")];
    for id in ["", "127.0.0.1:5555"] {
        let mut chosen = None;
        let logs = capture_warnings(|| chosen = Some(choose_serial(&adb(id, true), &only)));
        assert_eq!(chosen.unwrap().unwrap(), "127.0.0.1:16384");
        assert_eq!(
            logs,
            vec![(
                LogLevel::Warning,
                format!("Device '{id}' not found, using device '127.0.0.1:16384' instead.")
            )]
        );
    }
    let present = [
        device("127.0.0.1:5555", "device"),
        device("127.0.0.1:16384", "device"),
    ];
    let mut chosen = None;
    let logs =
        capture_warnings(|| chosen = Some(choose_serial(&adb("127.0.0.1:5555", true), &present)));
    assert_eq!(chosen.unwrap().unwrap(), "127.0.0.1:5555");
    assert!(logs.is_empty());
}

#[test]
fn broken_adb_settings_refuse_to_choose_a_device() {
    assert!(check_adb_settings(None).is_ok());
    let err = check_adb_settings(Some("cannot parse settings")).unwrap_err();
    assert!(err
        .to_string()
        .contains("ADB settings of this profile cannot be read"));
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("0");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("ADB.toml"),
        "[device
id = 
",
    )
    .unwrap();
    let loaded = load_settings(dir.path(), 0);
    assert!(loaded.adb_error.is_some());
    assert_eq!(loaded.settings.adb, AdbSettings::default());
    let ok = tempfile::tempdir().unwrap();
    assert_eq!(load_settings(ok.path(), 0).adb_error, None);
}

#[test]
fn auto_resolve_uses_the_only_device_then_common_ids() {
    let only = [device("127.0.0.1:16384", "device")];
    assert_eq!(
        choose_serial(&adb("127.0.0.1:5555", true), &only).unwrap(),
        "127.0.0.1:16384"
    );
    let two = [
        device("127.0.0.1:16384", "device"),
        device("127.0.0.1:7555", "device"),
    ];
    assert_eq!(
        choose_serial(&adb("127.0.0.1:5555", true), &two).unwrap(),
        "127.0.0.1:7555"
    );
    let offline = [
        device("127.0.0.1:5555", "offline"),
        device("127.0.0.1:16384", "device"),
        device("127.0.0.1:16416", "device"),
    ];
    let err = choose_serial(&adb("127.0.0.1:5555", true), &offline).unwrap_err();
    assert_eq!(
        err.to_string(),
        "adb error: Unable to resolve ADB device. Device ID '127.0.0.1:5555' not found. \
         Make sure the device is connected, ADB is enabled and check the `Show Debug info` \
         button."
    );
}
