use std::thread;
use std::time::{Duration, Instant};

use tb_core::{Point, Result, TbError};
use tb_vision::Image;

use crate::device::{Device, DisplayTarget};
use crate::screencap::fit_to_base_resolution;
use crate::stream::{DeviceStream, StreamOptions};

const SCREENCAP_ATTEMPTS: usize = 3;
const SCREENCAP_RETRY: Duration = Duration::from_millis(100);
const START_POLL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbScreenOptions {
    pub stall_after: Duration,
    pub start_timeout: Duration,
    pub display: Option<DisplayTarget>,
    pub stream: StreamOptions,
}

impl Default for AdbScreenOptions {
    fn default() -> Self {
        Self {
            stall_after: Duration::from_secs(5),
            start_timeout: Duration::from_secs(10),
            display: None,
            stream: StreamOptions::default(),
        }
    }
}

pub struct AdbScreen {
    device: Device,
    options: AdbScreenOptions,
    stream: Option<DeviceStream>,
    on_screencap: bool,
    fallback_logged: bool,
}

impl AdbScreen {
    pub fn new(device: Device, options: AdbScreenOptions) -> Self {
        let device = device.with_input_display(options.display.map(|d| d.logical_id));
        Self {
            device,
            options,
            stream: None,
            on_screencap: false,
            fallback_logged: false,
        }
    }

    fn start_stream(&self) -> Option<DeviceStream> {
        let mut options = self.options.stream.clone();
        if let Some(display) = self.options.display {
            options.display_id = Some(display.physical_id);
        }
        let mut stream = match DeviceStream::start_with(&self.device, options) {
            Ok(stream) => stream,
            Err(TbError::StreamingNotSupported(message)) => {
                tracing::warn!("{message}");
                return None;
            }
            Err(e) => {
                tracing::warn!("Could not start Device Stream ({e}), using screenshots instead");
                return None;
            }
        };
        let started = Instant::now();
        while started.elapsed() < self.options.start_timeout {
            if stream.latest_frame().is_some() {
                tracing::debug!("Device Stream started");
                return Some(stream);
            }
            thread::sleep(START_POLL);
        }
        tracing::error!("Could not start Device Stream using screenshots instead");
        stream.stop();
        None
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn display(&self) -> Option<DisplayTarget> {
        self.options.display
    }

    pub fn retarget(&mut self, package_prefixes: &[&str]) -> Result<Option<DisplayTarget>> {
        let target = self.device.resolve_display_target(package_prefixes)?;
        if target != self.options.display {
            self.options.display = target;
            self.device = self
                .device
                .clone()
                .with_input_display(target.map(|d| d.logical_id));
            if self.stream.is_some() {
                self.stop();
                self.start_streaming();
            }
        }
        Ok(target)
    }

    pub fn is_streaming(&self) -> bool {
        self.stream.is_some()
    }

    pub fn start_streaming(&mut self) -> bool {
        if self.stream.is_none() {
            self.on_screencap = false;
            self.stream = self.start_stream();
        }
        self.stream.is_some()
    }

    pub fn capture(&mut self) -> Result<Image> {
        if let Some(stream) = &self.stream {
            let frame = stream.latest_frame();
            let age = frame.as_ref().map(|f| f.received.elapsed());
            if let (Some(frame), Some(age)) = (frame, age) {
                if age <= self.options.stall_after {
                    self.on_screencap = false;
                    return fit_to_base_resolution(frame.image);
                }
            }
            if !self.on_screencap {
                self.on_screencap = true;
                let stall = self.options.stall_after.as_secs_f64();
                if self.fallback_logged {
                    tracing::debug!(
                        "Device Stream has no frame newer than {stall:.1}s, falling back to screencap"
                    );
                } else {
                    self.fallback_logged = true;
                    tracing::warn!(
                        "Device Stream has no frame newer than {stall:.1}s, falling back to screencap"
                    );
                }
            }
        }
        fit_to_base_resolution(self.screencap()?)
    }

    fn screencap(&self) -> Result<Image> {
        let display = self.options.display.map(|d| d.physical_id);
        let mut last = None;
        for attempt in 1..=SCREENCAP_ATTEMPTS {
            match self.device.screencap(display) {
                Ok(image) => return Ok(image),
                Err(e) => {
                    tracing::debug!(
                        "Attempt {attempt}/{SCREENCAP_ATTEMPTS}: Failed to process screenshot: {e}"
                    );
                    last = Some(e);
                    if attempt < SCREENCAP_ATTEMPTS {
                        thread::sleep(SCREENCAP_RETRY);
                    }
                }
            }
        }
        Err(last.unwrap_or_else(|| TbError::Adb("screencap failed".into())))
    }

    pub fn tap(&self, point: Point) -> Result<()> {
        self.device.tap(point)
    }

    pub fn swipe(&self, start: Point, end: Point, duration: Duration) -> Result<()> {
        self.device.swipe(start, end, duration)
    }

    pub fn key(&self, code: u32) -> Result<()> {
        self.device.key(code)
    }

    pub fn stop(&mut self) {
        if let Some(mut stream) = self.stream.take() {
            stream.stop();
        }
    }
}

impl Drop for AdbScreen {
    fn drop(&mut self) {
        self.stop();
    }
}
