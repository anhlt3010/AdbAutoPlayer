use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tb_core::{Point, Result, TbError};
use tb_vision::Image;

use crate::cancel::{CancelToken, Clock};
use crate::screen::{GameApp, Screen};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Tap(Point),
    Swipe(Point, Point, Duration),
    Key(u32),
}

#[derive(Default)]
struct ScreenState {
    frames: VecDeque<Option<Image>>,
    last: Option<Image>,
    stream_frames: VecDeque<Image>,
    last_stream: Option<Image>,
    stream_supported: bool,
    streaming: bool,
    stream_starts: usize,
    captures: usize,
    inputs: Vec<Input>,
    retargets: Vec<Vec<String>>,
}

#[derive(Clone)]
pub struct ScriptedScreen {
    state: Arc<Mutex<ScreenState>>,
}

impl ScriptedScreen {
    pub fn new(frames: Vec<Image>) -> Self {
        Self {
            state: Arc::new(Mutex::new(ScreenState {
                frames: frames.into_iter().map(Some).collect(),
                stream_supported: true,
                ..ScreenState::default()
            })),
        }
    }

    pub fn push(&self, frame: Image) {
        lock(&self.state).frames.push_back(Some(frame));
    }

    pub fn push_failure(&self) {
        lock(&self.state).frames.push_front(None);
    }

    pub fn set_stream_frames(&self, frames: Vec<Image>) {
        lock(&self.state).stream_frames = frames.into();
    }

    pub fn set_stream_supported(&self, supported: bool) {
        lock(&self.state).stream_supported = supported;
    }

    pub fn inputs(&self) -> Vec<Input> {
        lock(&self.state).inputs.clone()
    }

    pub fn captures(&self) -> usize {
        lock(&self.state).captures
    }

    pub fn stream_starts(&self) -> usize {
        lock(&self.state).stream_starts
    }

    pub fn is_streaming(&self) -> bool {
        lock(&self.state).streaming
    }

    pub fn retargets(&self) -> Vec<Vec<String>> {
        lock(&self.state).retargets.clone()
    }
}

impl Screen for ScriptedScreen {
    fn capture(&mut self) -> Result<Image> {
        let mut s = lock(&self.state);
        s.captures += 1;
        if s.streaming {
            if let Some(frame) = s.stream_frames.pop_front() {
                s.last_stream = Some(frame);
            }
            if let Some(frame) = s.last_stream.clone() {
                return Ok(frame);
            }
        }
        match s.frames.pop_front() {
            Some(Some(frame)) => {
                s.last = Some(frame.clone());
                Ok(frame)
            }
            Some(None) => Err(TbError::Adb("scripted capture failure".into())),
            None => s
                .last
                .clone()
                .ok_or_else(|| TbError::Adb("no scripted frame".into())),
        }
    }

    fn tap(&mut self, point: Point) -> Result<()> {
        lock(&self.state).inputs.push(Input::Tap(point));
        Ok(())
    }

    fn swipe(&mut self, start: Point, end: Point, duration: Duration) -> Result<()> {
        lock(&self.state)
            .inputs
            .push(Input::Swipe(start, end, duration));
        Ok(())
    }

    fn key(&mut self, code: u32) -> Result<()> {
        lock(&self.state).inputs.push(Input::Key(code));
        Ok(())
    }

    fn start_stream(&mut self) -> bool {
        let mut s = lock(&self.state);
        s.stream_starts += 1;
        s.streaming = s.stream_supported;
        s.streaming
    }

    fn stop_stream(&mut self) {
        lock(&self.state).streaming = false;
    }

    fn is_streaming(&self) -> bool {
        lock(&self.state).streaming
    }

    fn retarget(&mut self, package_prefixes: &[&str]) -> Result<()> {
        lock(&self.state)
            .retargets
            .push(package_prefixes.iter().map(|p| p.to_string()).collect());
        Ok(())
    }
}

struct AppState {
    package: String,
    running: bool,
    installed: Vec<String>,
    start_on_launch: bool,
    launches: Vec<String>,
    resumed_queries: usize,
}

#[derive(Clone)]
pub struct FakeApp {
    state: Arc<Mutex<AppState>>,
}

pub const LAUNCHER_PACKAGE: &str = "com.android.launcher3";

impl FakeApp {
    pub fn running(package: &str) -> Self {
        Self {
            state: Arc::new(Mutex::new(AppState {
                package: package.to_string(),
                running: true,
                installed: vec![package.to_string()],
                start_on_launch: true,
                launches: Vec::new(),
                resumed_queries: 0,
            })),
        }
    }

    pub fn set_running(&self, running: bool) {
        lock(&self.state).running = running;
    }

    pub fn set_installed(&self, packages: Vec<String>) {
        lock(&self.state).installed = packages;
    }

    pub fn set_start_on_launch(&self, start: bool) {
        lock(&self.state).start_on_launch = start;
    }

    pub fn launches(&self) -> Vec<String> {
        lock(&self.state).launches.clone()
    }

    pub fn resumed_queries(&self) -> usize {
        lock(&self.state).resumed_queries
    }
}

impl GameApp for FakeApp {
    fn resumed_apps(&mut self) -> Result<Vec<String>> {
        let mut s = lock(&self.state);
        s.resumed_queries += 1;
        let mut apps = vec![LAUNCHER_PACKAGE.to_string()];
        if s.running {
            apps.push(s.package.clone());
        }
        Ok(apps)
    }

    fn installed_packages(&mut self, name_filter: &str) -> Result<Vec<String>> {
        Ok(lock(&self.state)
            .installed
            .iter()
            .filter(|p| p.contains(name_filter))
            .cloned()
            .collect())
    }

    fn launch(&mut self, package: &str) -> Result<()> {
        let mut s = lock(&self.state);
        s.launches.push(package.to_string());
        if s.start_on_launch {
            s.package = package.to_string();
            s.running = true;
        }
        Ok(())
    }
}

struct ClockState {
    now: Instant,
    start: Instant,
    sleeps: Vec<Duration>,
}

#[derive(Clone)]
pub struct ManualClock {
    state: Arc<Mutex<ClockState>>,
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl ManualClock {
    pub fn new() -> Self {
        let start = Instant::now();
        Self {
            state: Arc::new(Mutex::new(ClockState {
                now: start,
                start,
                sleeps: Vec::new(),
            })),
        }
    }

    pub fn advance(&self, duration: Duration) {
        lock(&self.state).now += duration;
    }

    pub fn elapsed(&self) -> Duration {
        let s = lock(&self.state);
        s.now - s.start
    }

    pub fn sleeps(&self) -> Vec<Duration> {
        lock(&self.state).sleeps.clone()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Instant {
        lock(&self.state).now
    }

    fn sleep(&self, duration: Duration, cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        let mut s = lock(&self.state);
        s.sleeps.push(duration);
        s.now += duration;
        Ok(())
    }
}
