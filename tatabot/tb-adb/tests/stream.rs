mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::{png_bytes, psnr, FakeAdb, Reply};
use openh264::encoder::{BitRate, Encoder, EncoderConfig, QpRange};
use openh264::formats::{RgbSliceU8, YUVBuffer};
use openh264::OpenH264API;
use tb_adb::{
    yuv420_to_bgr, AdbScreen, AdbScreenOptions, DeviceStream, DisplayTarget, StreamOptions,
};
use tb_vision::Image;

const SERIAL: &str = "127.0.0.1:5555";
const W: u32 = 288;
const H: u32 = 512;

fn source_image() -> Image {
    let mut data = Vec::with_capacity((W * H * 3) as usize);
    for y in 0..H {
        for x in 0..W {
            let inside = (60..200).contains(&x) && (100..260).contains(&y);
            let b = if inside { 40 } else { (x * 255 / W) as u8 };
            let g = if inside { 180 } else { (y * 255 / H) as u8 };
            let r = if inside {
                220
            } else {
                ((x + y) * 255 / (W + H)) as u8
            };
            data.extend([b, g, r]);
        }
    }
    Image::new(W, H, data).unwrap()
}

fn encode(image: &Image, frames: usize) -> Vec<u8> {
    encode_frames(image, frames).concat()
}

fn encode_frames(image: &Image, frames: usize) -> Vec<Vec<u8>> {
    let config = EncoderConfig::new()
        .bitrate(BitRate::from_bps(20_000_000))
        .qp(QpRange::new(0, 18));
    let mut encoder = Encoder::with_api_config(OpenH264API::from_source(), config).unwrap();
    let rgb: Vec<u8> = image
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(
        &rgb,
        (image.width as usize, image.height as usize),
    ));
    (0..frames)
        .map(|_| encoder.encode(&yuv).unwrap().to_vec())
        .collect()
}

fn device_with_stream(stream: Reply) -> (FakeAdb, tb_adb::Device) {
    let adb = FakeAdb::start().with_device(SERIAL, "device");
    adb.reply(
        "wm size",
        Reply::Bytes(format!("Physical size: {W}x{H}\n").into_bytes()),
    );
    adb.reply("screenrecord", stream);
    let device = adb.client().device(SERIAL);
    (adb, device)
}

fn fast_options() -> StreamOptions {
    StreamOptions {
        display_id: None,
        first_frame_timeout: Duration::from_secs(4),
        retry_delay: Duration::from_millis(100),
    }
}

fn wait_for_frame(stream: &DeviceStream, limit: Duration) -> Option<tb_adb::Frame> {
    let started = Instant::now();
    while started.elapsed() < limit {
        if let Some(frame) = stream.latest_frame() {
            return Some(frame);
        }
        thread::sleep(Duration::from_millis(20));
    }
    None
}

#[test]
fn yuv_conversion_matches_pyav_rgb24_exactly() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let yuv = std::fs::read(dir.join("yuv420p_96x64.yuv")).unwrap();
    let rgb = std::fs::read(dir.join("yuv420p_96x64.rgb")).unwrap();
    let (w, h) = (96usize, 64usize);
    let (y, rest) = yuv.split_at(w * h);
    let (u, v) = rest.split_at(w * h / 4);
    let image = yuv420_to_bgr(y, u, v, w, h, (w, w / 2, w / 2)).unwrap();
    let expected: Vec<u8> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    assert_eq!(image.data, expected);
}

#[test]
fn yuv_conversion_rejects_short_planes() {
    assert!(yuv420_to_bgr(&[0; 10], &[0; 4], &[0; 4], 4, 4, (4, 2, 2)).is_err());
}

#[test]
fn stream_decodes_encoded_frames() {
    let source = source_image();
    let (adb, device) = device_with_stream(Reply::Hold(encode(&source, 2)));
    let mut stream = DeviceStream::start_with(&device, fast_options()).unwrap();
    let frame = wait_for_frame(&stream, Duration::from_secs(10)).expect("no frame decoded");
    assert_eq!((frame.image.width, frame.image.height), (W, H));
    let quality = psnr(&frame.image.data, &source.data);
    assert!(quality > 35.0, "PSNR {quality:.2} dB");
    assert!(frame.received.elapsed() < Duration::from_secs(10));
    assert!(adb.services().contains(&format!(
        "shell:screenrecord --output-format=h264 --size {W}x{H} --bit-rate 2000000 -"
    )));
    stream.stop();
    assert!(stream.latest_frame().is_none());
}

#[test]
fn stream_passes_display_id_like_python() {
    let (adb, device) = device_with_stream(Reply::Hold(Vec::new()));
    let mut options = fast_options();
    options.display_id = Some(4619827767814508545);
    let mut stream = DeviceStream::start_with(&device, options).unwrap();
    let started = Instant::now();
    while !adb.services().iter().any(|s| s.contains("screenrecord")) {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(20));
    }
    stream.stop();
    assert!(adb.services().contains(&format!(
        "shell:screenrecord --output-format=h264 --size {W}x{H} --display-id 4619827767814508545 --bit-rate 2000000 -"
    )));
}

#[test]
fn bluestacks_uses_time_limit_without_size() {
    let (adb, device) = device_with_stream(Reply::Hold(Vec::new()));
    adb.reply(
        "getprop",
        Reply::Bytes(b"[ro.bst.version]: [5]\n[ro.product.brand]: [BlueStacks]\n".to_vec()),
    );
    let mut stream = DeviceStream::start_with(&device, fast_options()).unwrap();
    let started = Instant::now();
    while !adb.services().iter().any(|s| s.contains("screenrecord")) {
        assert!(started.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(20));
    }
    stream.stop();
    assert!(adb
        .services()
        .contains(&"shell:screenrecord --output-format=h264 --time-limit=1 -".to_string()));
}

#[test]
fn no_first_frame_switches_to_time_limit() {
    let (adb, device) = device_with_stream(Reply::Hold(Vec::new()));
    let mut options = fast_options();
    options.first_frame_timeout = Duration::from_millis(300);
    let mut stream = DeviceStream::start_with(&device, options).unwrap();
    let started = Instant::now();
    while !adb.services().iter().any(|s| s.contains("--time-limit=1")) {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            adb.services()
        );
        thread::sleep(Duration::from_millis(20));
    }
    stream.stop();
    assert!(adb.services().contains(&format!(
        "shell:screenrecord --output-format=h264 --size {W}x{H} --bit-rate 2000000 --time-limit=1 -"
    )));
}

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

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
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

fn capture_logs() -> (LogBuffer, tracing::subscriber::DefaultGuard) {
    let buffer = LogBuffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    (buffer, tracing::subscriber::set_default(subscriber))
}

fn screen_options(stall_after: Duration) -> AdbScreenOptions {
    AdbScreenOptions {
        stall_after,
        start_timeout: Duration::from_secs(10),
        display: None,
        stream: fast_options(),
    }
}

fn small_png(width: u32, height: u32) -> Vec<u8> {
    png_bytes(width, height, false, |x, y| {
        [(x % 256) as u8, (y % 256) as u8, 9]
    })
}

#[test]
fn stalled_stream_falls_back_to_screencap() {
    let (logs, _guard) = capture_logs();
    let source = source_image();
    let (adb, device) = device_with_stream(Reply::Hold(encode(&source, 2)));
    adb.reply("screencap", Reply::Bytes(small_png(540, 960)));
    let mut screen = AdbScreen::new(device, screen_options(Duration::from_millis(400)));
    assert!(screen.start_streaming());
    let first = screen.capture().unwrap();
    assert_eq!((first.width, first.height), (1080, 1920));
    assert!(!adb.services().iter().any(|s| s.contains("screencap")));
    let from_stream = tb_vision::resize_bilinear(&source, 1080, 1920);
    assert!(psnr(&first.data, &from_stream.data) > 35.0);

    thread::sleep(Duration::from_millis(600));
    let second = screen.capture().unwrap();
    let third = screen.capture().unwrap();
    assert_eq!((second.width, second.height), (1080, 1920));
    assert_eq!(second, third);
    let screencaps = adb
        .services()
        .iter()
        .filter(|s| s.as_str() == "shell:screencap -p")
        .count();
    assert_eq!(screencaps, 2);
    let text = logs.text();
    assert_eq!(
        text.matches("falling back to screencap").count(),
        1,
        "{text}"
    );
    screen.stop();
}

fn screencap_count(adb: &FakeAdb) -> usize {
    adb.services()
        .iter()
        .filter(|s| s.as_str() == "shell:screencap -p")
        .count()
}

fn fallback_lines(text: &str, level: &str) -> usize {
    text.lines()
        .filter(|l| l.contains(level) && l.contains("falling back to screencap"))
        .count()
}

#[test]
fn fallback_warns_once_per_screen_across_stall_episodes() {
    let (logs, _guard) = capture_logs();
    let source = source_image();
    let frames = encode_frames(&source, 4);
    let (adb, device) = device_with_stream(Reply::Paced(vec![
        (Duration::ZERO, frames[..2].concat()),
        (Duration::from_millis(1500), frames[2..].concat()),
    ]));
    adb.reply("screencap", Reply::Bytes(small_png(540, 960)));
    let mut screen = AdbScreen::new(device, screen_options(Duration::from_millis(400)));
    assert!(screen.start_streaming());
    screen.capture().unwrap();
    assert_eq!(screencap_count(&adb), 0);

    thread::sleep(Duration::from_millis(600));
    screen.capture().unwrap();
    assert_eq!(screencap_count(&adb), 1);

    let started = Instant::now();
    loop {
        let before = screencap_count(&adb);
        screen.capture().unwrap();
        if screencap_count(&adb) == before {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "stream never recovered"
        );
        thread::sleep(Duration::from_millis(50));
    }

    thread::sleep(Duration::from_millis(600));
    let before = screencap_count(&adb);
    screen.capture().unwrap();
    assert_eq!(screencap_count(&adb), before + 1);
    screen.stop();

    let text = logs.text();
    assert_eq!(fallback_lines(&text, "WARN"), 1, "{text}");
    assert!(fallback_lines(&text, "DEBUG") >= 1, "{text}");
}

#[test]
fn stream_that_never_starts_uses_screencap() {
    let (logs, _guard) = capture_logs();
    let (adb, device) = device_with_stream(Reply::Hold(Vec::new()));
    adb.reply("screencap", Reply::Bytes(small_png(1080, 1920)));
    let mut options = screen_options(Duration::from_secs(5));
    options.start_timeout = Duration::from_millis(300);
    let mut screen = AdbScreen::new(device, options);
    assert!(!screen.start_streaming());
    let image = screen.capture().unwrap();
    assert_eq!((image.width, image.height), (1080, 1920));
    assert!(adb.services().contains(&"shell:screencap -p".to_string()));
    let text = logs.text();
    assert!(text.contains("Could not start Device Stream"), "{text}");
}

#[test]
fn streaming_off_uses_screencap_and_display_target() {
    let adb = FakeAdb::start().with_device(SERIAL, "device");
    adb.reply("screencap", Reply::Bytes(small_png(1080, 1920)));
    let device = adb.client().device(SERIAL);
    let mut options = screen_options(Duration::from_secs(5));
    options.display = Some(DisplayTarget {
        physical_id: 99,
        logical_id: 3,
    });
    let mut screen = AdbScreen::new(device, options);
    screen.capture().unwrap();
    screen.tap(tb_core::Point::new(5, 6)).unwrap();
    screen
        .swipe(
            tb_core::Point::new(1, 2),
            tb_core::Point::new(3, 4),
            Duration::from_millis(250),
        )
        .unwrap();
    screen.key(4).unwrap();
    assert_eq!(
        adb.services(),
        vec![
            "shell:screencap -p -d 99",
            "shell:input -d 3 tap 5 6",
            "shell:input -d 3 swipe 1 2 3 4 250",
            "shell:input -d 3 keyevent 4",
        ]
    );
}

#[test]
fn streaming_can_be_started_later_and_stopped() {
    let source = source_image();
    let (_adb, device) = device_with_stream(Reply::Hold(encode(&source, 2)));
    let options = screen_options(Duration::from_secs(5));
    let mut screen = AdbScreen::new(device, options);
    assert!(!screen.is_streaming());
    assert!(screen.start_streaming());
    assert!(screen.is_streaming());
    assert!(screen.start_streaming());
    screen.stop();
    assert!(!screen.is_streaming());
}

#[test]
fn screen_capture_with_wrong_aspect_ratio_is_err() {
    let adb = FakeAdb::start().with_device(SERIAL, "device");
    adb.reply("screencap", Reply::Bytes(small_png(720, 1600)));
    let options = screen_options(Duration::from_secs(5));
    let mut screen = AdbScreen::new(adb.client().device(SERIAL), options);
    assert!(matches!(
        screen.capture(),
        Err(tb_core::TbError::Resolution { .. })
    ));
}

#[test]
fn construction_neither_streams_nor_warns() {
    let (logs, _guard) = capture_logs();
    let source = source_image();
    let (adb, device) = device_with_stream(Reply::Hold(encode(&source, 2)));
    adb.reply("screencap", Reply::Bytes(small_png(1080, 1920)));
    let mut screen = AdbScreen::new(device, AdbScreenOptions::default());
    assert!(!screen.is_streaming());
    screen.capture().unwrap();
    assert!(
        !adb.services().iter().any(|s| s.contains("screenrecord")),
        "{:?}",
        adb.services()
    );
    let text = logs.text();
    assert!(!text.contains("Real-time Display Streaming"), "{text}");
    assert!(!text.contains("Device Stream"), "{text}");
}

#[test]
fn default_options_keep_python_timeouts() {
    let options = AdbScreenOptions::default();
    assert_eq!(options.stall_after, Duration::from_secs(5));
    assert_eq!(options.start_timeout, Duration::from_secs(10));
    assert_eq!(options.stream.first_frame_timeout, Duration::from_secs(4));
    assert_eq!(options.display, None);
}
