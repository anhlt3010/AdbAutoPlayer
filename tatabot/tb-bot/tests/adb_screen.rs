#[path = "../../tb-adb/tests/common/mod.rs"]
mod common;
mod support;

use std::time::Duration;

use common::{png_bytes, FakeAdb, Reply};
use support::capture_logs;
use tb_adb::{AdbScreen, AdbScreenOptions, Device};
use tb_bot::{GameApp, Screen, Session, Templates, GAME_PACKAGE};
use tb_core::{Point, TbError};
use tb_settings::ProfileSettings;

const SERIAL: &str = "127.0.0.1:5555";

fn assert_screen<T: Screen>() {}
fn assert_game_app<T: GameApp>() {}

#[test]
fn adb_types_implement_the_bot_traits() {
    assert_screen::<AdbScreen>();
    assert_game_app::<Device>();
}

fn screen_without_stream(adb: &FakeAdb) -> AdbScreen {
    AdbScreen::new(adb.client().device(SERIAL), AdbScreenOptions::default())
}

#[test]
fn adb_screen_forwards_through_the_screen_trait() {
    let adb = FakeAdb::start().with_device(SERIAL, "device");
    adb.reply(
        "screencap",
        Reply::Bytes(png_bytes(1080, 1920, false, |_, _| [1, 2, 3])),
    );
    let mut boxed: Box<dyn Screen> = Box::new(screen_without_stream(&adb));
    let image = boxed.capture().unwrap();
    assert_eq!((image.width, image.height), (1080, 1920));
    boxed.tap(Point::new(5, 6)).unwrap();
    boxed
        .swipe(
            Point::new(1, 2),
            Point::new(3, 4),
            Duration::from_millis(250),
        )
        .unwrap();
    boxed.key(4).unwrap();
    assert!(!boxed.is_streaming());
    boxed.stop_stream();
    assert_eq!(
        adb.services(),
        vec![
            "shell:screencap -p",
            "shell:input tap 5 6",
            "shell:input swipe 1 2 3 4 250",
            "shell:input keyevent 4",
        ]
    );
}

#[test]
fn device_lists_resumed_apps_like_python() {
    let adb = FakeAdb::start().with_device(SERIAL, "device");
    adb.reply(
        "dumpsys activity activities",
        Reply::Bytes(
            b"com.android.launcher3\ncom.farlightgames.pgame.gp.vn\n\ncom.android.launcher3\n"
                .to_vec(),
        ),
    );
    let mut device = adb.client().device(SERIAL);
    assert_eq!(
        GameApp::resumed_apps(&mut device).unwrap(),
        vec!["com.android.launcher3", "com.farlightgames.pgame.gp.vn"]
    );
    assert_eq!(
        adb.services(),
        vec![
            "shell:dumpsys activity activities | grep ResumedActivity | cut -d \"{\" -f2 | cut -d ' ' -f3 | cut -d \"/\" -f1"
        ]
    );
}

#[test]
fn device_lists_installed_packages_like_python() {
    let adb = FakeAdb::start().with_device(SERIAL, "device");
    adb.reply(
        "pm list packages",
        Reply::Bytes(
            b"package:com.farlightgames.pgame.gp.vn\npackage:com.other\npackage:com.farlightgames.pgame.gp.vn.beta\n"
                .to_vec(),
        ),
    );
    let mut device = adb.client().device(SERIAL);
    assert_eq!(
        device
            .installed_packages("com.farlightgames.pgame.gp.vn")
            .unwrap(),
        vec![
            "com.farlightgames.pgame.gp.vn",
            "com.farlightgames.pgame.gp.vn.beta"
        ]
    );
    assert_eq!(
        adb.services(),
        vec!["shell:pm list packages com.farlightgames.pgame.gp.vn"]
    );
}

#[test]
fn device_launches_with_monkey_like_python() {
    let adb = FakeAdb::start().with_device(SERIAL, "device");
    let mut device = adb.client().device(SERIAL);
    device.launch("com.farlightgames.pgame.gp.vn").unwrap();
    assert_eq!(
        adb.services(),
        vec!["shell:monkey -p com.farlightgames.pgame.gp.vn -c android.intent.category.LAUNCHER 1"]
    );
    adb.reply(
        "monkey",
        Reply::Bytes(b"** No activities found to run, monkey aborted.\n".to_vec()),
    );
    let err = device.launch("com.farlightgames.pgame.gp.vn").unwrap_err();
    assert!(matches!(err, TbError::GameStart(_)), "{err:?}");
    assert_eq!(err.to_string(), "Game cannot be started");
}

const DISABLED_WARNING: &str = "Real-time Display Streaming is disabled in ADB Settings";

fn adb_session(streaming_setting: bool) -> (FakeAdb, Session) {
    let adb = FakeAdb::start().with_device(SERIAL, "device");
    adb.reply(
        "dumpsys activity activities",
        Reply::Bytes(
            format!(
                "{GAME_PACKAGE}
"
            )
            .into_bytes(),
        ),
    );
    adb.reply(
        "screencap",
        Reply::Bytes(png_bytes(1080, 1920, false, |_, _| [1, 2, 3])),
    );
    adb.reply(
        "wm size",
        Reply::Bytes(
            b"Physical size: 1080x1920
"
            .to_vec(),
        ),
    );
    adb.reply("screenrecord", Reply::Hold(Vec::new()));
    let device = adb.client().device(SERIAL);
    let options = AdbScreenOptions {
        start_timeout: Duration::from_millis(300),
        ..AdbScreenOptions::default()
    };
    let screen = AdbScreen::new(device.clone(), options);
    let mut settings = ProfileSettings::default();
    settings.adb.device.streaming = streaming_setting;
    let session = Session::new(
        Box::new(screen),
        Box::new(device),
        settings,
        Templates::default(),
        std::env::temp_dir().join("tb-bot-no-models"),
    );
    (adb, session)
}

fn stream_requests(adb: &FakeAdb) -> usize {
    adb.services()
        .iter()
        .filter(|s| s.contains("screenrecord"))
        .count()
}

#[test]
fn adb_session_open_eyes_without_streaming_neither_warns_nor_streams() {
    let (logs, _guard) = capture_logs();
    let (adb, mut session) = adb_session(true);
    session.open_eyes(false).unwrap();
    assert_eq!(stream_requests(&adb), 0);
    assert!(!session.screen.is_streaming());
    let text = logs.text();
    assert!(!text.contains(DISABLED_WARNING), "{text}");
}

#[test]
fn adb_session_open_eyes_with_streaming_starts_the_stream() {
    let (logs, _guard) = capture_logs();
    let (adb, mut session) = adb_session(true);
    assert_eq!(stream_requests(&adb), 0);
    session.open_eyes(true).unwrap();
    assert!(stream_requests(&adb) >= 1, "{:?}", adb.services());
    let text = logs.text();
    assert!(!text.contains(DISABLED_WARNING), "{text}");
}

#[test]
fn adb_session_with_streaming_disabled_warns_once_and_does_not_stream() {
    let (logs, _guard) = capture_logs();
    let (adb, mut session) = adb_session(false);
    session.open_eyes(true).unwrap();
    assert_eq!(stream_requests(&adb), 0);
    assert!(!session.screen.is_streaming());
    let text = logs.text();
    assert_eq!(text.matches(DISABLED_WARNING).count(), 1, "{text}");
}
