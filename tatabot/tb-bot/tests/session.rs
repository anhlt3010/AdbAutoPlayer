mod support;

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use support::{capture_logs, golden_screen, paste, rig, rig_with, solid, template};
use tb_bot::testing::Input;
use tb_bot::{
    apply_vertical_offset, CancelToken, EventSink, FindOptions, SystemClock, TaskEvent,
    GAME_PACKAGE, MORE_GROUP_BUTTON, OK_BUTTON, OPEN_ALL_BUTTON,
};
use tb_core::{Confidence, Point, TbError};
use tb_settings::ProfileSettings;
use tb_vision::Image;

fn with_templates(placed: &[(&str, u32, u32)]) -> Image {
    let mut screen = golden_screen("victory_screen.png");
    for &(name, x, y) in placed {
        paste(&mut screen, &template(name), x, y);
    }
    screen
}

fn centre_of(name: &str, x: u32, y: u32) -> Point {
    let tpl = template(name);
    Point::new((x + tpl.width / 2) as i32, (y + tpl.height / 2) as i32)
}

fn taps(inputs: &[Input]) -> Vec<Point> {
    inputs
        .iter()
        .filter_map(|i| match i {
            Input::Tap(p) => Some(*p),
            _ => None,
        })
        .collect()
}

#[test]
fn wait_for_times_out_with_template_name() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    let err = r
        .session
        .wait_for(OK_BUTTON, Duration::from_secs(2))
        .unwrap_err();
    match err {
        TbError::Timeout(message) => assert_eq!(
            message,
            "Could not find Template: 'ok_button.png' after 2 seconds"
        ),
        other => panic!("expected a timeout, got {other:?}"),
    }
    assert_eq!(r.screen.captures(), 5);
    assert_eq!(r.clock.sleeps(), vec![Duration::from_millis(500); 4]);
}

#[test]
fn wait_for_timeout_message_keeps_fractional_seconds() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    let err = r
        .session
        .wait_for(OK_BUTTON, Duration::from_millis(1500))
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Could not find Template: 'ok_button.png' after 1.5 seconds"
    );
}

#[test]
fn wait_for_with_custom_message() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    let err = r
        .session
        .wait_for_with(
            OK_BUTTON,
            &FindOptions::default(),
            Duration::from_secs(1),
            Some("Pinball screen did not open."),
        )
        .unwrap_err();
    assert_eq!(err.to_string(), "Pinball screen did not open.");
}

#[test]
fn wait_for_returns_once_the_template_shows() {
    let blank = solid(400, 300, [0, 0, 0]);
    let mut shown = blank.clone();
    paste(&mut shown, &template(OK_BUTTON), 50, 60);
    let mut r = rig(vec![blank.clone(), blank, shown]);
    let hit = r
        .session
        .wait_for(OK_BUTTON, Duration::from_secs(10))
        .unwrap();
    assert_eq!(hit.region.top_left, Point::new(50, 60));
    assert_eq!(r.clock.sleeps().len(), 2);
}

#[test]
fn cancel_token_stops_sleep_within_100ms() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    let cancel = CancelToken::new();
    r.session = r
        .session
        .with_cancel(cancel.clone())
        .with_clock(Arc::new(SystemClock));
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        let at = Instant::now();
        cancel.cancel();
        at
    });
    let started = Instant::now();
    let result = r.session.sleep_cancellable(Duration::from_secs(10));
    let returned = Instant::now();
    let cancelled_at = canceller.join().unwrap();
    assert!(matches!(result, Err(TbError::Cancelled)), "{result:?}");
    assert!(returned.duration_since(cancelled_at) < Duration::from_millis(100));
    assert!(returned.duration_since(started) < Duration::from_secs(1));
}

#[test]
fn cancelled_session_stops_waiting_and_capturing() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    r.session.cancel.cancel();
    assert!(matches!(
        r.session.sleep_cancellable(Duration::from_secs(5)),
        Err(TbError::Cancelled)
    ));
    assert!(matches!(
        r.session.wait_for(OK_BUTTON, Duration::from_secs(5)),
        Err(TbError::Cancelled)
    ));
    assert!(r.clock.sleeps().is_empty());
}

#[test]
fn system_clock_sleeps_the_full_duration_when_not_cancelled() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    r.session = r.session.with_clock(Arc::new(SystemClock));
    let started = Instant::now();
    r.session
        .sleep_cancellable(Duration::from_millis(60))
        .unwrap();
    assert!(started.elapsed() >= Duration::from_millis(60));
}

#[test]
fn find_any_returns_the_first_match_in_list_order() {
    let screen = with_templates(&[(OK_BUTTON, 488, 1738), (MORE_GROUP_BUTTON, 100, 300)]);
    let mut r = rig(vec![screen]);
    let (name, hit) = r
        .session
        .find_any(&[OPEN_ALL_BUTTON, OK_BUTTON, MORE_GROUP_BUTTON])
        .unwrap()
        .unwrap();
    assert_eq!(name, OK_BUTTON);
    assert_eq!(hit.region.top_left, Point::new(488, 1738));
    let (name, _) = r
        .session
        .find_any(&[MORE_GROUP_BUTTON, OK_BUTTON])
        .unwrap()
        .unwrap();
    assert_eq!(name, MORE_GROUP_BUTTON);
    assert_eq!(r.screen.captures(), 2);
}

#[test]
fn find_any_returns_none_and_unknown_names_error() {
    let mut r = rig(vec![golden_screen("victory_screen.png")]);
    assert!(r.session.find_any(&[OK_BUTTON]).unwrap().is_none());
    let err = r.session.find_any(&["nope.png"]).unwrap_err();
    assert!(err.to_string().contains("nope.png"), "{err}");
}

#[test]
fn find_options_default_to_python_threshold_and_colour() {
    let options = FindOptions::default();
    assert_eq!(options.threshold, Confidence(0.9));
    assert!(!options.grayscale);
    assert_eq!(options.mode, tb_vision::MatchMode::Best);
}

#[test]
fn tap_template_taps_the_centre_of_the_match() {
    let screen = with_templates(&[(OK_BUTTON, 488, 1738)]);
    let mut r = rig(vec![screen]);
    assert!(r.session.tap_template(OK_BUTTON).unwrap());
    assert_eq!(
        taps(&r.screen.inputs()),
        vec![centre_of(OK_BUTTON, 488, 1738)]
    );
    assert!(!r.session.tap_template(OPEN_ALL_BUTTON).unwrap());
    assert_eq!(r.screen.inputs().len(), 1);
}

#[test]
fn tap_common_buttons_taps_open_all() {
    let (logs, _guard) = capture_logs();
    let mut r = rig(vec![with_templates(&[(OPEN_ALL_BUTTON, 648, 1672)])]);
    assert!(r.session.tap_common_buttons().unwrap());
    assert_eq!(
        taps(&r.screen.inputs()),
        vec![centre_of(OPEN_ALL_BUTTON, 648, 1672)]
    );
    let text = logs.text();
    assert!(
        text.contains("INFO") && text.contains("Mở Tất Cả button shown, pressing it."),
        "{text}"
    );
    assert!(!text.contains("Tapped"), "{text}");
}

#[test]
fn tap_common_buttons_taps_ok() {
    let (logs, _guard) = capture_logs();
    let mut r = rig(vec![with_templates(&[(OK_BUTTON, 488, 1738)])]);
    assert!(r.session.tap_common_buttons().unwrap());
    assert_eq!(
        taps(&r.screen.inputs()),
        vec![centre_of(OK_BUTTON, 488, 1738)]
    );
    assert!(logs.text().contains("OK button shown, pressing it."));
}

#[test]
fn tap_common_buttons_taps_more_group() {
    let (logs, _guard) = capture_logs();
    let mut r = rig(vec![with_templates(&[(MORE_GROUP_BUTTON, 330, 1672)])]);
    assert!(r.session.tap_common_buttons().unwrap());
    assert_eq!(
        taps(&r.screen.inputs()),
        vec![centre_of(MORE_GROUP_BUTTON, 330, 1672)]
    );
    assert!(logs
        .text()
        .contains("Mở thêm nhóm button shown, pressing it."));
}

#[test]
fn tap_common_buttons_prefers_open_all_over_more_group() {
    let mut r = rig(vec![with_templates(&[
        (MORE_GROUP_BUTTON, 100, 300),
        (OPEN_ALL_BUTTON, 648, 1672),
    ])]);
    assert!(r.session.tap_common_buttons().unwrap());
    assert_eq!(
        taps(&r.screen.inputs()),
        vec![centre_of(OPEN_ALL_BUTTON, 648, 1672)]
    );
}

#[test]
fn tap_common_buttons_returns_false_when_none_is_shown() {
    let mut r = rig(vec![golden_screen("victory_screen.png")]);
    assert!(!r.session.tap_common_buttons().unwrap());
    assert!(r.screen.inputs().is_empty());
}

fn rows(values: &[u8]) -> Image {
    let data = values.iter().flat_map(|&v| [v, v, v, v, v, v]).collect();
    Image::new(2, values.len() as u32, data).unwrap()
}

#[test]
fn vertical_offset_shifts_the_screenshot_like_python() {
    let image = rows(&[1, 2, 3, 4, 5]);
    assert_eq!(apply_vertical_offset(&image, 0), image);
    assert_eq!(apply_vertical_offset(&image, 2), rows(&[3, 4, 5, 5, 5]));
    assert_eq!(apply_vertical_offset(&image, -1), rows(&[1, 1, 2, 3, 4]));
}

#[test]
fn vertical_offset_applies_to_captures_and_input() {
    let mut settings = ProfileSettings::default();
    settings.adb.device.vertical_offset = 2;
    let mut r = rig_with(vec![rows(&[1, 2, 3, 4, 5])], settings);
    assert_eq!(r.session.capture().unwrap(), rows(&[3, 4, 5, 5, 5]));
    r.session.tap(Point::new(10, 20)).unwrap();
    r.session
        .swipe(
            Point::new(1, 2),
            Point::new(3, 4),
            Duration::from_millis(300),
        )
        .unwrap();
    r.session.press_back().unwrap();
    assert_eq!(
        r.screen.inputs(),
        vec![
            Input::Tap(Point::new(10, 22)),
            Input::Swipe(
                Point::new(1, 4),
                Point::new(3, 6),
                Duration::from_millis(300)
            ),
            Input::Key(4),
        ]
    );
}

#[test]
fn ensure_game_running_starts_the_game_and_waits_startup_seconds() {
    let (logs, _guard) = capture_logs();
    let mut settings = ProfileSettings::default();
    settings.coc.auto_battle.startup_wait_seconds = 42;
    let mut r = rig_with(vec![solid(400, 300, [0, 0, 0])], settings);
    r.app.set_running(false);
    r.app.set_installed(vec![
        format!("{GAME_PACKAGE}.beta"),
        GAME_PACKAGE.to_string(),
    ]);
    assert!(r.session.ensure_game_running().unwrap());
    assert_eq!(r.app.launches(), vec![GAME_PACKAGE.to_string()]);
    assert_eq!(
        r.clock.sleeps(),
        vec![Duration::from_secs(15), Duration::from_secs(42)]
    );
    assert!(logs
        .text()
        .contains("Clash of Critters is not running, restarting."));
}

#[test]
fn ensure_game_running_does_nothing_when_running() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    assert!(!r.session.ensure_game_running().unwrap());
    assert!(r.app.launches().is_empty());
    assert!(r.clock.sleeps().is_empty());
}

#[test]
fn start_game_fails_when_not_installed() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    r.app.set_running(false);
    r.app.set_installed(Vec::new());
    let err = r.session.start_game().unwrap_err();
    assert!(matches!(err, TbError::GameStart(_)));
    assert_eq!(
        err.to_string(),
        format!("Game is not installed, no package matches: {GAME_PACKAGE}")
    );
}

#[test]
fn installed_variant_is_used_when_the_exact_package_is_missing() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    r.app.set_running(false);
    let variant = format!("{GAME_PACKAGE}.beta");
    r.app.set_installed(vec![variant.clone()]);
    r.session.start_game().unwrap();
    assert_eq!(r.app.launches(), vec![variant]);
}

#[test]
fn closed_game_is_reported_at_most_every_30_seconds() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    assert!(r.session.is_game_running().unwrap());
    r.session.capture().unwrap();
    r.app.set_running(false);
    r.clock.advance(Duration::from_secs(29));
    r.session.capture().unwrap();
    r.clock.advance(Duration::from_secs(1));
    let err = r.session.capture().unwrap_err();
    assert!(matches!(err, TbError::GameNotRunning(_)));
    assert_eq!(err.to_string(), "Game was closed");
}

#[test]
fn no_game_check_before_the_game_was_seen() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    r.app.set_running(false);
    r.session.capture().unwrap();
    assert_eq!(r.app.resumed_queries(), 0);
}

#[test]
fn failed_capture_reports_a_closed_game_instead() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    assert!(r.session.is_game_running().unwrap());
    r.session.capture().unwrap();
    r.app.set_running(false);
    r.screen.push_failure();
    let err = r.session.capture().unwrap_err();
    assert_eq!(err.to_string(), "Game was closed");
}

#[test]
fn failed_capture_with_the_game_running_keeps_the_capture_error() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    assert!(r.session.is_game_running().unwrap());
    r.screen.push_failure();
    let err = r.session.capture().unwrap_err();
    assert!(matches!(err, TbError::Adb(_)), "{err:?}");
}

fn base_screen() -> Image {
    solid(1080, 1920, [10, 20, 30])
}

#[test]
fn open_eyes_starts_the_stream_when_allowed() {
    let mut r = rig(vec![base_screen()]);
    r.screen.set_stream_frames(vec![base_screen()]);
    r.session.open_eyes(true).unwrap();
    assert!(r.screen.is_streaming());
    assert_eq!(r.screen.stream_starts(), 1);
    assert!(r.app.launches().is_empty());
}

#[test]
fn open_eyes_without_streaming_stops_a_running_stream() {
    let mut r = rig(vec![base_screen()]);
    r.screen.set_stream_frames(vec![base_screen()]);
    r.session.open_eyes(true).unwrap();
    r.session.open_eyes(false).unwrap();
    assert!(!r.screen.is_streaming());
}

#[test]
fn open_eyes_respects_streaming_disabled_in_adb_settings() {
    let (logs, _guard) = capture_logs();
    let mut settings = ProfileSettings::default();
    settings.adb.device.streaming = false;
    let mut r = rig_with(vec![base_screen()], settings);
    r.session.open_eyes(true).unwrap();
    assert!(!r.screen.is_streaming());
    assert_eq!(r.screen.stream_starts(), 0);
    assert!(logs
        .text()
        .contains("Real-time Display Streaming is disabled in ADB Settings"));
}

#[test]
fn open_eyes_without_streaming_neither_warns_nor_starts_a_stream() {
    let (logs, _guard) = capture_logs();
    let mut r = rig(vec![base_screen()]);
    r.screen.set_stream_frames(vec![base_screen()]);
    r.session.open_eyes(false).unwrap();
    assert_eq!(r.screen.stream_starts(), 0);
    assert!(!r.screen.is_streaming());
    let text = logs.text();
    assert!(!text.contains("Real-time Display Streaming"), "{text}");
}

#[test]
fn open_eyes_with_streaming_disabled_warns_exactly_once() {
    let (logs, _guard) = capture_logs();
    let mut settings = ProfileSettings::default();
    settings.adb.device.streaming = false;
    let mut r = rig_with(vec![base_screen()], settings);
    r.session.open_eyes(true).unwrap();
    assert_eq!(
        logs.text()
            .matches("Real-time Display Streaming is disabled in ADB Settings")
            .count(),
        1
    );
}

#[test]
fn open_eyes_stops_a_stream_with_the_wrong_resolution() {
    let (logs, _guard) = capture_logs();
    let mut r = rig(vec![base_screen()]);
    r.screen.set_stream_frames(vec![solid(540, 960, [0, 0, 0])]);
    r.session.open_eyes(true).unwrap();
    assert!(!r.screen.is_streaming());
    assert!(logs.text().contains("stopping Device Streaming"));
}

#[test]
fn open_eyes_fails_on_a_screenshot_with_the_wrong_resolution() {
    let mut r = rig(vec![solid(720, 1600, [0, 0, 0])]);
    let err = r.session.open_eyes(false).unwrap_err();
    assert!(
        matches!(
            err,
            TbError::Resolution {
                width: 720,
                height: 1600,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn open_eyes_starts_a_closed_game() {
    let (logs, _guard) = capture_logs();
    let mut r = rig(vec![base_screen()]);
    r.app.set_running(false);
    r.app.set_installed(vec![GAME_PACKAGE.to_string()]);
    r.session.open_eyes(false).unwrap();
    assert_eq!(r.app.launches(), vec![GAME_PACKAGE.to_string()]);
    assert_eq!(r.clock.sleeps(), vec![Duration::from_secs(15)]);
    assert!(logs
        .text()
        .contains("Game is not running, trying to start the game."));
}

#[test]
fn open_eyes_fails_when_the_game_does_not_start() {
    let mut r = rig(vec![base_screen()]);
    r.app.set_running(false);
    r.app.set_installed(vec![GAME_PACKAGE.to_string()]);
    r.app.set_start_on_launch(false);
    let err = r.session.open_eyes(false).unwrap_err();
    assert!(matches!(err, TbError::GameNotRunning(_)));
    assert_eq!(err.to_string(), "Game could not be started, exiting...");
}

#[test]
fn events_reach_the_sink() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    let (sink, events) = EventSink::channel();
    r.session = r.session.with_events(sink);
    r.session.events.emit(TaskEvent::OpenCardTeaching {
        viewer_mode: "dojo".into(),
    });
    assert_eq!(
        events.try_recv().unwrap(),
        TaskEvent::OpenCardTeaching {
            viewer_mode: "dojo".into()
        }
    );
}

#[test]
fn default_event_sink_drops_events() {
    let r = rig(vec![solid(400, 300, [0, 0, 0])]);
    r.session.events.emit(TaskEvent::OpenCardTeaching {
        viewer_mode: "battle".into(),
    });
}

#[test]
fn wait_for_any_rechecks_once_and_keeps_the_template_order() {
    let both = with_templates(&[(OK_BUTTON, 50, 60), (OPEN_ALL_BUTTON, 300, 900)]);
    let mut r = rig(vec![both]);
    let (name, hit) = r
        .session
        .wait_for_any(&[OPEN_ALL_BUTTON, OK_BUTTON], Duration::from_secs(5), None)
        .unwrap();
    assert_eq!(name, OPEN_ALL_BUTTON);
    assert_eq!(hit.region.top_left, Point::new(300, 900));
    assert_eq!(r.screen.captures(), 2);
    assert_eq!(r.clock.sleeps(), vec![Duration::from_millis(500)]);
}

#[test]
fn wait_for_any_recheck_prefers_an_earlier_template_that_appeared() {
    let only_ok = with_templates(&[(OK_BUTTON, 50, 60)]);
    let both = with_templates(&[(OK_BUTTON, 50, 60), (OPEN_ALL_BUTTON, 300, 900)]);
    let mut r = rig(vec![only_ok, both]);
    let (name, _) = r
        .session
        .wait_for_any(&[OPEN_ALL_BUTTON, OK_BUTTON], Duration::from_secs(5), None)
        .unwrap();
    assert_eq!(name, OPEN_ALL_BUTTON);
}

#[test]
fn wait_for_any_polls_until_one_shows() {
    let blank = solid(400, 300, [0, 0, 0]);
    let mut shown = blank.clone();
    paste(&mut shown, &template(OK_BUTTON), 50, 60);
    let mut r = rig(vec![blank.clone(), blank, shown]);
    let (name, hit) = r
        .session
        .wait_for_any(&[OPEN_ALL_BUTTON, OK_BUTTON], Duration::from_secs(10), None)
        .unwrap();
    assert_eq!(name, OK_BUTTON);
    assert_eq!(hit.region.top_left, Point::new(50, 60));
    assert_eq!(r.screen.captures(), 4);
    assert_eq!(r.clock.sleeps(), vec![Duration::from_millis(500); 3]);
}

#[test]
fn wait_for_any_times_out_with_the_python_message() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    let err = r
        .session
        .wait_for_any(&[OK_BUTTON, OPEN_ALL_BUTTON], Duration::from_secs(2), None)
        .unwrap_err();
    match err {
        TbError::Timeout(message) => assert_eq!(
            message,
            "None of the templates ['ok_button.png', 'open_all_button.png'] were found \
             after 2 seconds"
        ),
        other => panic!("expected a timeout, got {other:?}"),
    }
    assert_eq!(r.screen.captures(), 5);
    assert_eq!(r.clock.sleeps(), vec![Duration::from_millis(500); 4]);
    assert_eq!(r.clock.elapsed(), Duration::from_secs(2));
}

#[test]
fn wait_for_any_custom_message_also_on_a_failed_recheck() {
    let shown = with_templates(&[(OK_BUTTON, 50, 60)]);
    let blank = solid(400, 300, [0, 0, 0]);
    let mut r = rig(vec![shown, blank]);
    let err = r
        .session
        .wait_for_any(
            &[OK_BUTTON],
            Duration::from_secs(5),
            Some("Pinball screen did not open."),
        )
        .unwrap_err();
    assert_eq!(err.to_string(), "Pinball screen did not open.");
    assert_eq!(r.screen.captures(), 8);
    assert_eq!(r.clock.sleeps(), vec![Duration::from_millis(500); 7]);
}

#[test]
fn wait_for_any_stops_when_cancelled() {
    let mut r = rig(vec![solid(400, 300, [0, 0, 0])]);
    r.session.cancel.cancel();
    assert!(matches!(
        r.session
            .wait_for_any(&[OK_BUTTON], Duration::from_secs(5), None),
        Err(TbError::Cancelled)
    ));
    assert!(r.clock.sleeps().is_empty());
    assert_eq!(r.screen.captures(), 0);
}
