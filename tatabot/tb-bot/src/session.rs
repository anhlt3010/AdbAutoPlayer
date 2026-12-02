use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tb_core::{Confidence, Point, Result, TbError};
use tb_settings::ProfileSettings;
use tb_vision::{find_template, Image, MatchMode, MatchResult};

use crate::cancel::{CancelToken, Clock, SystemClock};
use crate::events::EventSink;
use crate::ocr::OcrHandle;
use crate::quick_formation::py_repr_str;
use crate::screen::{GameApp, Screen};
use crate::templates::Templates;

pub const GAME_PACKAGE: &str = "com.farlightgames.pgame.gp.vn";
pub const BASE_RESOLUTION: (u32, u32) = (1080, 1920);
pub const DEFAULT_THRESHOLD: Confidence = Confidence(0.9);
pub const POLL_DELAY: Duration = Duration::from_millis(500);
pub const GAME_RUNNING_CHECK_INTERVAL: Duration = Duration::from_secs(30);
pub const LAUNCH_SETTLE: Duration = Duration::from_secs(15);
pub const WAIT_ANY_RECHECK: Duration = Duration::from_secs(3);

pub const OPEN_ALL_BUTTON: &str = "open_all_button.png";
pub const OK_BUTTON: &str = "ok_button.png";
pub const MORE_GROUP_BUTTON: &str = "more_group_button.png";
pub const COMMON_BUTTONS: [&str; 3] = [OPEN_ALL_BUTTON, OK_BUTTON, MORE_GROUP_BUTTON];

const PACKAGE_PREFIXES: [&str; 1] = [GAME_PACKAGE];
const BACK_KEY: u32 = 4;

pub(crate) fn common_button_log(name: &str) -> Option<&'static str> {
    match name {
        OPEN_ALL_BUTTON => Some("Mở Tất Cả button shown, pressing it."),
        OK_BUTTON => Some("OK button shown, pressing it."),
        MORE_GROUP_BUTTON => Some("Mở thêm nhóm button shown, pressing it."),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FindOptions {
    pub threshold: Confidence,
    pub grayscale: bool,
    pub mode: MatchMode,
}

impl Default for FindOptions {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_THRESHOLD,
            grayscale: false,
            mode: MatchMode::Best,
        }
    }
}

pub fn apply_vertical_offset(image: &Image, offset: i32) -> Image {
    if offset == 0 || image.height == 0 {
        return image.clone();
    }
    let stride = image.width as usize * 3;
    let last = i64::from(image.height) - 1;
    let mut data = Vec::with_capacity(image.data.len());
    for y in 0..i64::from(image.height) {
        let src = (y + i64::from(offset)).clamp(0, last) as usize;
        data.extend_from_slice(&image.data[src * stride..(src + 1) * stride]);
    }
    Image {
        width: image.width,
        height: image.height,
        data,
    }
}

fn seconds(duration: Duration) -> String {
    format!("{}", duration.as_secs_f64())
}

pub struct Session {
    pub screen: Box<dyn Screen>,
    pub app: Box<dyn GameApp>,
    pub ocr: OcrHandle,
    pub settings: ProfileSettings,
    pub cancel: CancelToken,
    pub events: EventSink,
    pub templates: Templates,
    clock: Arc<dyn Clock>,
    target_package: Option<String>,
    last_running_check: Option<Instant>,
}

impl Session {
    pub fn new(
        screen: Box<dyn Screen>,
        app: Box<dyn GameApp>,
        settings: ProfileSettings,
        templates: Templates,
        ocr_models_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            screen,
            app,
            ocr: OcrHandle::new(ocr_models_dir),
            settings,
            cancel: CancelToken::new(),
            events: EventSink::default(),
            templates,
            clock: Arc::new(SystemClock),
            target_package: None,
            last_running_check: None,
        }
    }

    pub fn with_cancel(mut self, cancel: CancelToken) -> Self {
        self.cancel = cancel;
        self
    }

    pub fn with_events(mut self, events: EventSink) -> Self {
        self.events = events;
        self
    }

    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    pub fn now(&self) -> Instant {
        self.clock.now()
    }

    pub fn sleep_cancellable(&self, duration: Duration) -> Result<()> {
        self.cancel.check()?;
        self.clock.sleep(duration, &self.cancel)
    }

    pub fn capture(&mut self) -> Result<Image> {
        self.cancel.check()?;
        self.raise_if_game_closed(false)?;
        match self.screen.capture() {
            Ok(image) => Ok(apply_vertical_offset(
                &image,
                self.settings.adb.device.vertical_offset,
            )),
            Err(e @ TbError::Resolution { .. }) => Err(e),
            Err(e) => {
                self.raise_if_game_closed(true)?;
                Err(e)
            }
        }
    }

    fn raise_if_game_closed(&mut self, force: bool) -> Result<()> {
        if self.target_package.is_none() {
            return Ok(());
        }
        let now = self.clock.now();
        if let Some(last) = self.last_running_check {
            if !force && now.saturating_duration_since(last) < GAME_RUNNING_CHECK_INTERVAL {
                return Ok(());
            }
        }
        self.last_running_check = Some(now);
        if self.is_game_running()? {
            Ok(())
        } else {
            Err(TbError::GameNotRunning("Game was closed".into()))
        }
    }

    pub fn find_any(&mut self, names: &[&str]) -> Result<Option<(String, MatchResult)>> {
        self.find_any_with(names, &FindOptions::default())
    }

    pub fn find_any_with(
        &mut self,
        names: &[&str],
        options: &FindOptions,
    ) -> Result<Option<(String, MatchResult)>> {
        let image = self.capture()?;
        self.find_any_in(&image, names, options)
    }

    pub fn find_any_in(
        &self,
        image: &Image,
        names: &[&str],
        options: &FindOptions,
    ) -> Result<Option<(String, MatchResult)>> {
        for name in names {
            let template = self.templates.get(name)?;
            if let Some(hit) = find_template(
                image,
                template,
                options.mode,
                options.threshold,
                options.grayscale,
            )? {
                return Ok(Some(((*name).to_string(), hit)));
            }
        }
        Ok(None)
    }

    pub fn wait_for(&mut self, name: &str, timeout: Duration) -> Result<MatchResult> {
        self.wait_for_with(name, &FindOptions::default(), timeout, None)
    }

    pub fn wait_for_with(
        &mut self,
        name: &str,
        options: &FindOptions,
        timeout: Duration,
        message: Option<&str>,
    ) -> Result<MatchResult> {
        let message = message.map_or_else(
            || {
                format!(
                    "Could not find Template: '{name}' after {} seconds",
                    seconds(timeout)
                )
            },
            str::to_string,
        );
        let end = self.clock.now() + timeout;
        loop {
            if let Some((_, hit)) = self.find_any_with(&[name], options)? {
                tracing::debug!("wait_for_template: {name} found");
                return Ok(hit);
            }
            if self.clock.now() >= end {
                break;
            }
            self.sleep_cancellable(POLL_DELAY)?;
        }
        Err(TbError::Timeout(message))
    }

    pub fn wait_for_any(
        &mut self,
        names: &[&str],
        timeout: Duration,
        timeout_message: Option<&str>,
    ) -> Result<(String, MatchResult)> {
        let message = timeout_message.map_or_else(
            || {
                let listed: Vec<String> = names.iter().map(|n| py_repr_str(n)).collect();
                format!(
                    "None of the templates [{}] were found after {} seconds",
                    listed.join(", "),
                    seconds(timeout)
                )
            },
            str::to_string,
        );
        self.poll_any(names, timeout, &message)?;
        self.sleep_cancellable(POLL_DELAY)?;
        self.poll_any(names, WAIT_ANY_RECHECK, &message)
    }

    fn poll_any(
        &mut self,
        names: &[&str],
        timeout: Duration,
        message: &str,
    ) -> Result<(String, MatchResult)> {
        let end = self.clock.now() + timeout;
        loop {
            if let Some(found) = self.find_any(names)? {
                return Ok(found);
            }
            if self.clock.now() >= end {
                return Err(TbError::Timeout(message.to_string()));
            }
            self.sleep_cancellable(POLL_DELAY)?;
        }
    }

    fn offset(&self, point: Point) -> Point {
        Point::new(point.x, point.y + self.settings.adb.device.vertical_offset)
    }

    fn tap_quiet(&mut self, point: Point) -> Result<()> {
        let real = self.offset(point);
        self.screen.tap(real)
    }

    pub fn tap(&mut self, point: Point) -> Result<()> {
        self.tap_quiet(point)?;
        tracing::debug!("Tapped: Point(x={}, y={})", point.x, point.y);
        Ok(())
    }

    pub fn tap_template(&mut self, name: &str) -> Result<bool> {
        match self.find_any(&[name])? {
            Some((_, hit)) => {
                self.tap_quiet(hit.region.center())?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()> {
        let (start, end) = (self.offset(start), self.offset(end));
        self.screen.swipe(start, end, duration)
    }

    pub fn press_back(&mut self) -> Result<()> {
        self.screen.key(BACK_KEY)
    }

    pub fn tap_common_buttons(&mut self) -> Result<bool> {
        let Some((name, hit)) = self.find_any(&COMMON_BUTTONS)? else {
            return Ok(false);
        };
        let Some(message) = common_button_log(&name) else {
            return Ok(false);
        };
        tracing::info!("{message}");
        self.tap_quiet(hit.region.center())?;
        Ok(true)
    }

    pub fn is_game_running(&mut self) -> Result<bool> {
        let apps = self.app.resumed_apps()?;
        if let Some(target) = &self.target_package {
            return Ok(apps.iter().any(|a| a == target));
        }
        let found = apps
            .into_iter()
            .find(|app| PACKAGE_PREFIXES.iter().any(|p| app.contains(p)));
        let running = found.is_some();
        if running {
            self.target_package = found;
        }
        Ok(running)
    }

    fn find_installed_package(&mut self) -> Result<Option<String>> {
        for prefix in PACKAGE_PREFIXES {
            let packages = self.app.installed_packages(prefix)?;
            if packages.iter().any(|p| p == prefix) {
                return Ok(Some(prefix.to_string()));
            }
            if let Some(first) = packages.into_iter().next() {
                return Ok(Some(first));
            }
        }
        Ok(None)
    }

    pub fn start_game(&mut self) -> Result<()> {
        if self.target_package.is_none() {
            self.target_package = self.find_installed_package()?;
        }
        let Some(package) = self.target_package.clone() else {
            return Err(TbError::GameStart(format!(
                "Game is not installed, no package matches: {}",
                PACKAGE_PREFIXES.join(", ")
            )));
        };
        self.app.launch(&package)?;
        self.sleep_cancellable(LAUNCH_SETTLE)?;
        self.screen.retarget(&PACKAGE_PREFIXES)
    }

    pub fn ensure_game_running(&mut self) -> Result<bool> {
        if self.is_game_running()? {
            return Ok(false);
        }
        tracing::warn!("Clash of Critters is not running, restarting.");
        self.start_game()?;
        let wait = self.settings.coc.auto_battle.startup_wait_seconds;
        self.sleep_cancellable(Duration::from_secs(u64::from(wait)))?;
        Ok(true)
    }

    pub fn open_eyes(&mut self, device_streaming: bool) -> Result<()> {
        if !self.is_game_running()? {
            tracing::warn!("Game is not running, trying to start the game.");
            self.start_game()?;
            if !self.is_game_running()? {
                return Err(TbError::GameNotRunning(
                    "Game could not be started, exiting...".into(),
                ));
            }
        }
        self.start_device_streaming(device_streaming)?;
        self.check_capture_resolution(false)
    }

    fn start_device_streaming(&mut self, device_streaming: bool) -> Result<()> {
        if !device_streaming {
            if self.screen.is_streaming() {
                tracing::debug!("Stopping device streaming");
                self.screen.stop_stream();
            }
            return Ok(());
        }
        if self.screen.is_streaming() {
            tracing::debug!("Device stream already started");
            return Ok(());
        }
        if !self.settings.adb.device.streaming {
            tracing::warn!("Real-time Display Streaming is disabled in ADB Settings");
            return Ok(());
        }
        self.screen.start_stream();
        self.check_capture_resolution(true)
    }

    fn check_capture_resolution(&mut self, device_streaming_check: bool) -> Result<()> {
        let (width, height) = match self.capture() {
            Ok(image) => (image.width, image.height),
            Err(TbError::Resolution { width, height, .. }) => (width, height),
            Err(e) => return Err(e),
        };
        let (expected_width, expected_height) = BASE_RESOLUTION;
        if (width, height) == BASE_RESOLUTION {
            return Ok(());
        }
        if device_streaming_check {
            tracing::warn!(
                "Device Stream resolution ({width}, {height}) does not match Display \
                 Resolution {expected_width}x{expected_height}, stopping Device Streaming"
            );
            self.screen.stop_stream();
            return Ok(());
        }
        tracing::error!(
            "Screenshot resolution ({width}, {height}) does not match Display Resolution \
             {expected_width}x{expected_height}, exiting..."
        );
        Err(TbError::Resolution {
            width,
            height,
            expected_width,
            expected_height,
        })
    }
}
