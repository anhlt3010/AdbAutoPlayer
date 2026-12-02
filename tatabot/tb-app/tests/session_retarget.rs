use std::sync::Arc;

use tb_bot::testing::{FakeApp, ManualClock, ScriptedScreen};
use tb_bot::{Session, Templates, GAME_PACKAGE};
use tb_settings::ProfileSettings;
use tb_vision::Image;

fn session(screen: &ScriptedScreen, app: &FakeApp) -> Session {
    Session::new(
        Box::new(screen.clone()),
        Box::new(app.clone()),
        ProfileSettings::default(),
        Templates::default(),
        std::env::temp_dir().join("tb-app-no-models"),
    )
    .with_clock(Arc::new(ManualClock::new()))
}

fn frame() -> Image {
    Image::new(1080, 1920, vec![0; 1080 * 1920 * 3]).unwrap()
}

#[test]
fn start_game_retargets_the_screen_after_the_launch() {
    let screen = ScriptedScreen::new(vec![frame()]);
    let app = FakeApp::running(GAME_PACKAGE);
    app.set_running(false);
    let mut session = session(&screen, &app);
    session.start_game().unwrap();
    assert_eq!(app.launches(), vec![GAME_PACKAGE.to_string()]);
    assert_eq!(screen.retargets(), vec![vec![GAME_PACKAGE.to_string()]]);
}

#[test]
fn ensure_game_running_retargets_only_when_it_restarts_the_game() {
    let screen = ScriptedScreen::new(vec![frame()]);
    let app = FakeApp::running(GAME_PACKAGE);
    let mut session = session(&screen, &app);
    assert!(!session.ensure_game_running().unwrap());
    assert!(screen.retargets().is_empty());
    app.set_running(false);
    assert!(session.ensure_game_running().unwrap());
    assert_eq!(screen.retargets().len(), 1);
}

#[test]
fn open_eyes_retargets_after_starting_a_closed_game() {
    let screen = ScriptedScreen::new(vec![frame()]);
    let app = FakeApp::running(GAME_PACKAGE);
    app.set_running(false);
    let mut session = session(&screen, &app);
    session.open_eyes(false).unwrap();
    assert_eq!(screen.retargets().len(), 1);
}
