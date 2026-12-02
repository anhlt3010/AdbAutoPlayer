use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use tb_core::{Result, TbError};
use tb_vision::Image;

use crate::client::is_timeout;
use crate::device::Device;

const READ_CHUNK: usize = 4096;
const READ_POLL: Duration = Duration::from_millis(100);
const STOP_POLL: Duration = Duration::from_millis(20);
const MAX_PENDING: usize = 1024 * 1024;
const BIT_RATE: u32 = 2_000_000;

const Y_COEFF: i32 = 9539;
const VR_COEFF: i32 = 13075;
const UB_COEFF: i32 = 16525;
const UG_COEFF: i32 = -3209;
const VG_COEFF: i32 = -6660;
const Y_OFFSET: i32 = 128;
const UV_OFFSET: i32 = 1024;

const EMULATOR_BOOL_PROPS: [&str; 3] = [
    "ro.kernel.qemu",
    "ro.boot.qemu",
    "ro.hardware.virtual_device",
];
const EMULATOR_MARKERS: [&str; 6] = ["ro.bst.", "nemu", "microvirt", "goldfish", "ranchu", "vbox"];

#[derive(Debug, Clone)]
pub struct Frame {
    pub image: Image,
    pub received: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamOptions {
    pub display_id: Option<u64>,
    pub first_frame_timeout: Duration,
    pub retry_delay: Duration,
}

impl Default for StreamOptions {
    fn default() -> Self {
        Self {
            display_id: None,
            first_frame_timeout: Duration::from_secs(4),
            retry_delay: Duration::from_secs(1),
        }
    }
}

#[derive(Default)]
struct Shared {
    running: AtomicBool,
    frames: AtomicU64,
    latest: Mutex<Option<Frame>>,
    socket: Mutex<Option<TcpStream>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Shared {
    fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn close_socket(&self) {
        if let Some(socket) = lock(&self.socket).take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

pub struct DeviceStream {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Flavour {
    emulator: bool,
    bluestacks: bool,
    time_limit: bool,
}

impl DeviceStream {
    pub fn start(device: &Device) -> Result<Self> {
        Self::start_with(device, StreamOptions::default())
    }

    pub fn start_with(device: &Device, options: StreamOptions) -> Result<Self> {
        let decoder = Decoder::new().map_err(|e| {
            TbError::StreamingNotSupported(format!(
                "No h264 decoders available cannot handle Device Streaming: {e}"
            ))
        })?;
        let flavour = detect_flavour(device)?;
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) && flavour.emulator {
            return Err(TbError::StreamingNotSupported(
                "Emulators running on macOS do not support Device Streaming \
                 you can try using your Phone."
                    .into(),
            ));
        }
        let shared = Arc::new(Shared::default());
        shared.running.store(true, Ordering::SeqCst);
        let worker = Worker {
            device: device.clone(),
            options,
            shared: Arc::clone(&shared),
            decoder,
            bluestacks: flavour.bluestacks,
            time_limit: flavour.time_limit,
            size: None,
            started: Instant::now(),
            first_frame_checked: false,
        };
        let thread = thread::Builder::new()
            .name("tb-adb-stream".into())
            .spawn(move || worker.run())
            .map_err(|e| TbError::Adb(format!("cannot start the stream thread: {e}")))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn latest_frame(&self) -> Option<Frame> {
        lock(&self.shared.latest).clone()
    }

    pub fn frame_count(&self) -> u64 {
        self.shared.frames.load(Ordering::SeqCst)
    }

    pub fn stop(&mut self) {
        self.shared.running.store(false, Ordering::SeqCst);
        self.shared.close_socket();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        *lock(&self.shared.latest) = None;
    }
}

impl Drop for DeviceStream {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker {
    device: Device,
    options: StreamOptions,
    shared: Arc<Shared>,
    decoder: Decoder,
    bluestacks: bool,
    time_limit: bool,
    size: Option<(u32, u32)>,
    started: Instant,
    first_frame_checked: bool,
}

impl Worker {
    fn run(mut self) {
        while self.shared.running() {
            if let Err(e) = self.handle_stream() {
                if self.shared.running() {
                    tracing::debug!("Stream error: {e}");
                }
                self.pause(self.options.retry_delay);
            }
            self.shared.close_socket();
        }
    }

    fn pause(&self, duration: Duration) {
        let until = Instant::now() + duration;
        while self.shared.running() && Instant::now() < until {
            thread::sleep(STOP_POLL);
        }
    }

    fn command(&mut self) -> String {
        if !self.bluestacks && self.size.is_none() {
            self.size = self.device.display_size().ok();
        }
        screenrecord_command(
            self.bluestacks,
            self.size,
            self.options.display_id,
            self.time_limit,
        )
    }

    fn first_frame_timed_out(&mut self) -> bool {
        if self.first_frame_checked || self.started.elapsed() < self.options.first_frame_timeout {
            return false;
        }
        self.first_frame_checked = true;
        if self.shared.frames.load(Ordering::SeqCst) > 0 {
            return false;
        }
        tracing::info!("Continuous stream capture timed out, falling back to --time-limit=1");
        self.time_limit = true;
        true
    }

    fn handle_stream(&mut self) -> Result<()> {
        let command = self.command();
        let mut conn = self.device.open_shell(&command)?;
        conn.set_read_timeout(READ_POLL)?;
        *lock(&self.shared.socket) = conn.try_clone_socket();
        if !self.shared.running() {
            return Ok(());
        }
        let mut splitter = NalSplitter::default();
        let mut chunk = [0u8; READ_CHUNK];
        while self.shared.running() {
            if self.first_frame_timed_out() {
                return Ok(());
            }
            match conn.read_some(&mut chunk) {
                Ok(0) => {
                    if let Some(last) = splitter.finish() {
                        self.decode(&last);
                    }
                    return Ok(());
                }
                Ok(n) => {
                    for nal in splitter.push(&chunk[..n]) {
                        self.decode(&nal);
                    }
                }
                Err(e) if is_timeout(&e) => {}
                Err(e) => {
                    return Err(TbError::Adb(format!("stream read: {e}")));
                }
            }
        }
        Ok(())
    }

    fn decode(&mut self, nal: &[u8]) {
        let Ok(Some(yuv)) = self.decoder.decode(nal) else {
            return;
        };
        let (width, height) = yuv.dimensions();
        let Ok(image) = yuv420_to_bgr(yuv.y(), yuv.u(), yuv.v(), width, height, yuv.strides())
        else {
            return;
        };
        *lock(&self.shared.latest) = Some(Frame {
            image,
            received: Instant::now(),
        });
        self.shared.frames.fetch_add(1, Ordering::SeqCst);
    }
}

fn screenrecord_command(
    bluestacks: bool,
    size: Option<(u32, u32)>,
    display_id: Option<u64>,
    time_limit: bool,
) -> String {
    let mut parts = vec![
        "screenrecord".to_string(),
        "--output-format=h264".to_string(),
    ];
    let display = display_id.map(|id| format!("--display-id {id}"));
    if bluestacks {
        parts.extend(display);
    } else {
        if let Some((w, h)) = size {
            parts.push(format!("--size {w}x{h}"));
        }
        parts.extend(display);
        parts.push(format!("--bit-rate {BIT_RATE}"));
    }
    let base = parts.join(" ");
    if time_limit {
        format!("{base} --time-limit=1 -")
    } else {
        format!("{base} -")
    }
}

fn getprop_value<'a>(props: &'a str, key: &str) -> Option<&'a str> {
    let pattern = format!("[{key}]:");
    let at = props.find(&pattern)?;
    let rest = props[at + pattern.len()..].trim_start().strip_prefix('[')?;
    let end = rest.find(']')?;
    Some(&rest[..end])
}

fn is_emulator(props: &str) -> bool {
    for key in EMULATOR_BOOL_PROPS {
        if let Some(value) = getprop_value(props, key) {
            if !matches!(value.trim(), "" | "0") {
                tracing::debug!("getprop {key}={value:?} assuming Emulator");
                return true;
            }
        }
    }
    EMULATOR_MARKERS.iter().any(|m| props.contains(m))
}

fn detect_flavour(device: &Device) -> Result<Flavour> {
    let props = String::from_utf8_lossy(&device.shell("getprop")?).into_owned();
    if !is_emulator(&props) {
        return Ok(Flavour {
            emulator: false,
            bluestacks: false,
            time_limit: false,
        });
    }
    let lower = props.to_lowercase();
    let bluestacks = Flavour {
        emulator: true,
        bluestacks: true,
        time_limit: true,
    };
    if lower.contains("bluestacks") {
        return Ok(bluestacks);
    }
    let Ok(events) = device.shell("getevent -pl") else {
        return Ok(Flavour {
            emulator: true,
            bluestacks: false,
            time_limit: true,
        });
    };
    if String::from_utf8_lossy(&events)
        .to_lowercase()
        .contains("bluestacks")
    {
        return Ok(bluestacks);
    }
    let continuous = ["mumu", "microvirt", "nemu"]
        .iter()
        .any(|m| lower.contains(m));
    Ok(Flavour {
        emulator: true,
        bluestacks: false,
        time_limit: !continuous,
    })
}

#[derive(Default)]
struct NalSplitter {
    pending: Vec<u8>,
    scanned: usize,
    starts: Vec<usize>,
}

impl NalSplitter {
    fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.pending.extend_from_slice(data);
        let from = self.scanned.saturating_sub(2);
        let mut i = from;
        while i + 2 < self.pending.len() {
            if self.pending[i] == 0 && self.pending[i + 1] == 0 && self.pending[i + 2] == 1 {
                let start = if i > 0 && self.pending[i - 1] == 0 {
                    i - 1
                } else {
                    i
                };
                if self.starts.last() != Some(&start) {
                    self.starts.push(start);
                }
                i += 3;
            } else {
                i += 1;
            }
        }
        self.scanned = self.pending.len();
        let mut out = Vec::new();
        if self.starts.len() >= 2 {
            for pair in self.starts.windows(2) {
                out.push(self.pending[pair[0]..pair[1]].to_vec());
            }
            let last = self.starts[self.starts.len() - 1];
            self.pending.drain(..last);
            self.scanned -= last;
            self.starts = vec![0];
        }
        if self.pending.len() > MAX_PENDING {
            let cut = self.pending.len() - MAX_PENDING;
            self.pending.drain(..cut);
            self.scanned = self.pending.len();
            self.starts.clear();
        }
        out
    }

    fn finish(&mut self) -> Option<Vec<u8>> {
        let first = *self.starts.first()?;
        let nal = self.pending[first..].to_vec();
        self.pending.clear();
        self.starts.clear();
        self.scanned = 0;
        Some(nal)
    }
}

fn plane_fits(plane: &[u8], stride: usize, width: usize, rows: usize) -> bool {
    rows == 0 || (stride >= width && plane.len() >= (rows - 1) * stride + width)
}

pub fn yuv420_to_bgr(
    y: &[u8],
    u: &[u8],
    v: &[u8],
    width: usize,
    height: usize,
    strides: (usize, usize, usize),
) -> Result<Image> {
    let (chroma_w, chroma_h) = (width.div_ceil(2), height.div_ceil(2));
    if width == 0
        || height == 0
        || !plane_fits(y, strides.0, width, height)
        || !plane_fits(u, strides.1, chroma_w, chroma_h)
        || !plane_fits(v, strides.2, chroma_w, chroma_h)
    {
        return Err(TbError::Image(format!(
            "yuv420 planes of {} / {} / {} bytes do not fit {width}x{height} with strides {strides:?}",
            y.len(),
            u.len(),
            v.len()
        )));
    }
    let mut data = vec![0u8; width * height * 3];
    let mut chroma = vec![(0i32, 0i32, 0i32); chroma_w];
    for row in 0..height {
        if row % 2 == 0 {
            let c = row / 2;
            for (cx, slot) in chroma.iter_mut().enumerate() {
                let cu = (i32::from(u[c * strides.1 + cx]) << 3) - UV_OFFSET;
                let cv = (i32::from(v[c * strides.2 + cx]) << 3) - UV_OFFSET;
                *slot = (
                    (cv * VR_COEFF) >> 16,
                    ((cu * UG_COEFF) >> 16) + ((cv * VG_COEFF) >> 16),
                    (cu * UB_COEFF) >> 16,
                );
            }
        }
        let luma = &y[row * strides.0..row * strides.0 + width];
        let out = &mut data[row * width * 3..(row + 1) * width * 3];
        for (x, (&yv, px)) in luma.iter().zip(out.as_chunks_mut::<3>().0).enumerate() {
            let l = (((i32::from(yv) << 3) - Y_OFFSET) * Y_COEFF) >> 16;
            let (r, g, b) = chroma[x / 2];
            *px = [
                (l + b).clamp(0, 255) as u8,
                (l + g).clamp(0, 255) as u8,
                (l + r).clamp(0, 255) as u8,
            ];
        }
    }
    Image::new(width as u32, height as u32, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitter_emits_complete_nals_only() {
        let mut s = NalSplitter::default();
        assert!(s.push(&[9, 9, 0, 0, 0, 1, 0x67, 1, 2]).is_empty());
        let out = s.push(&[3, 0, 0, 1, 0x68, 4]);
        assert_eq!(out, vec![vec![0, 0, 0, 1, 0x67, 1, 2, 3]]);
        let out = s.push(&[0, 0]);
        assert!(out.is_empty());
        let out = s.push(&[0, 1, 0x65]);
        assert_eq!(out, vec![vec![0, 0, 1, 0x68, 4]]);
        assert_eq!(s.finish(), Some(vec![0, 0, 0, 1, 0x65]));
    }

    #[test]
    fn screenrecord_arguments_match_python() {
        assert_eq!(
            screenrecord_command(false, Some((1080, 1920)), Some(5), false),
            "screenrecord --output-format=h264 --size 1080x1920 --display-id 5 --bit-rate 2000000 -"
        );
        assert_eq!(
            screenrecord_command(false, None, None, true),
            "screenrecord --output-format=h264 --bit-rate 2000000 --time-limit=1 -"
        );
        assert_eq!(
            screenrecord_command(true, Some((1, 1)), Some(2), true),
            "screenrecord --output-format=h264 --display-id 2 --time-limit=1 -"
        );
    }

    #[test]
    fn emulator_detection_matches_python() {
        assert!(is_emulator("[ro.kernel.qemu]: [1]"));
        assert!(!is_emulator("[ro.kernel.qemu]: [0]\n[ro.build.x]: [Build]"));
        assert!(!is_emulator("[ro.boot.qemu]: []"));
        assert!(is_emulator("[ro.product.name]: [nemu]"));
        assert!(is_emulator("[ro.bst.version]: [5]"));
        assert!(!is_emulator("[ro.product.brand]: [xiaomi]"));
    }
}
