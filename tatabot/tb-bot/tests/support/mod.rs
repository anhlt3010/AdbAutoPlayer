#![allow(dead_code)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use tb_bot::testing::{FakeApp, ManualClock, ScriptedScreen};
use tb_bot::{Session, Templates, GAME_PACKAGE};
use tb_settings::ProfileSettings;
use tb_vision::Image;

pub fn templates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("templates")
}

pub fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../golden/data")
}

pub fn templates() -> Templates {
    static CACHE: OnceLock<Templates> = OnceLock::new();
    CACHE
        .get_or_init(|| Templates::load(&templates_dir()).unwrap())
        .clone()
}

pub fn template(name: &str) -> Image {
    templates().get(name).unwrap().clone()
}

pub fn golden_screen(name: &str) -> Image {
    let bytes = std::fs::read(golden_dir().join("screens").join(name)).unwrap();
    Image::from_png(&bytes).unwrap()
}

pub fn solid(width: u32, height: u32, bgr: [u8; 3]) -> Image {
    let data = (0..width * height).flat_map(|_| bgr).collect();
    Image::new(width, height, data).unwrap()
}

pub fn paste(base: &mut Image, tpl: &Image, x: u32, y: u32) {
    let stride = base.width as usize * 3;
    let row = tpl.width as usize * 3;
    for ty in 0..tpl.height as usize {
        let at = (y as usize + ty) * stride + x as usize * 3;
        base.data[at..at + row].copy_from_slice(&tpl.data[ty * row..(ty + 1) * row]);
    }
}

pub struct Rig {
    pub session: Session,
    pub screen: ScriptedScreen,
    pub app: FakeApp,
    pub clock: ManualClock,
}

pub fn rig(frames: Vec<Image>) -> Rig {
    rig_with(frames, ProfileSettings::default())
}

pub fn rig_with(frames: Vec<Image>, settings: ProfileSettings) -> Rig {
    let screen = ScriptedScreen::new(frames);
    let app = FakeApp::running(GAME_PACKAGE);
    let clock = ManualClock::new();
    let session = Session::new(
        Box::new(screen.clone()),
        Box::new(app.clone()),
        settings,
        templates(),
        std::env::temp_dir().join("tb-bot-no-models"),
    )
    .with_clock(Arc::new(clock.clone()));
    Rig {
        session,
        screen,
        app,
        clock,
    }
}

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

pub fn capture_logs() -> (LogBuffer, tracing::subscriber::DefaultGuard) {
    let buffer = LogBuffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    (buffer, tracing::subscriber::set_default(subscriber))
}
