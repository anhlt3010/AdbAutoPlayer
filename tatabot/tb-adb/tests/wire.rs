mod common;

use std::net::TcpListener;
use std::time::{Duration, Instant};

use common::{png_bytes, FakeAdb, Reply};
use tb_adb::{fit_to_base_resolution, parse_display_target, AdbClient, AdbConfig, DisplayTarget};
use tb_core::{Point, TbError};
use tb_vision::Image;

const SERIAL: &str = "127.0.0.1:5555";

fn fake() -> FakeAdb {
    FakeAdb::start().with_device(SERIAL, "device")
}

fn pixel(x: u32, y: u32) -> [u8; 3] {
    [(x * 7) as u8, (y * 5) as u8, ((x + y) * 3) as u8]
}

#[test]
fn server_version_and_devices_are_listed() {
    let adb = fake().with_device("emulator-5554", "offline");
    let client = adb.client();
    assert_eq!(client.server_version().unwrap(), 0x29);
    let devices = client.devices().unwrap();
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0].serial, SERIAL);
    assert_eq!(devices[0].state, "device");
    assert_eq!(devices[1].serial, "emulator-5554");
    assert_eq!(devices[1].state, "offline");
    assert!(adb.commands().contains(&"host:devices".to_string()));
}

#[test]
fn shell_opens_transport_then_shell_service() {
    let adb = fake();
    adb.reply("echo hi", Reply::Bytes(b"hi\n".to_vec()));
    let out = adb.client().device(SERIAL).shell("echo hi").unwrap();
    assert_eq!(out, b"hi\n");
    let commands = adb.commands();
    let at = commands
        .iter()
        .position(|c| c == &format!("host:transport:{SERIAL}"))
        .unwrap();
    assert_eq!(commands[at + 1], "shell:echo hi");
}

#[test]
fn exec_out_uses_exec_service() {
    let adb = fake();
    adb.reply("cat /x", Reply::Bytes(vec![0, 1, 2, 13, 10]));
    let out = adb.client().device(SERIAL).exec_out("cat /x").unwrap();
    assert_eq!(out, vec![0, 1, 2, 13, 10]);
    assert!(adb.services().contains(&"exec:cat /x".to_string()));
}

#[test]
fn screencap_with_display_id_sends_dash_d() {
    let adb = fake();
    adb.reply("screencap", Reply::Bytes(png_bytes(4, 3, false, pixel)));
    let device = adb.client().device(SERIAL);
    let image = device.screencap(Some(4619827767814508545)).unwrap();
    assert_eq!((image.width, image.height), (4, 3));
    device.screencap(None).unwrap();
    assert_eq!(
        adb.services(),
        vec![
            "shell:screencap -p -d 4619827767814508545".to_string(),
            "shell:screencap -p".to_string(),
        ]
    );
}

#[test]
fn screencap_decodes_png_after_a_warning_prefix() {
    let adb = fake();
    let mut bytes = b"WARNING: linker: something\n".to_vec();
    bytes.extend(png_bytes(4, 3, false, pixel));
    adb.reply("screencap", Reply::Bytes(bytes));
    let image = adb.client().device(SERIAL).screencap(None).unwrap();
    assert_eq!(&image.data[..3], &[0, 0, 0]);
    let [r, g, b] = pixel(1, 2);
    assert_eq!(
        &image.data[(2 * 4 + 1) * 3..(2 * 4 + 1) * 3 + 3],
        &[b, g, r]
    );
}

#[test]
fn rgba_png_capture_is_converted_to_bgr() {
    let adb = fake();
    adb.reply("screencap", Reply::Bytes(png_bytes(3, 2, true, pixel)));
    let image = adb.client().device(SERIAL).screencap(None).unwrap();
    assert_eq!(image.data.len(), 3 * 2 * 3);
    let [r, g, b] = pixel(2, 1);
    assert_eq!(&image.data[(3 + 2) * 3..(3 + 2) * 3 + 3], &[b, g, r]);
}

fn raw_capture(width: u32, height: u32, format: u32, with_colorspace: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(width.to_le_bytes());
    out.extend(height.to_le_bytes());
    out.extend(format.to_le_bytes());
    if with_colorspace {
        out.extend(0u32.to_le_bytes());
    }
    for y in 0..height {
        for x in 0..width {
            let [r, g, b] = pixel(x, y);
            match format {
                5 => out.extend([b, g, r, 255]),
                _ => out.extend([r, g, b, 255]),
            }
        }
    }
    out
}

#[test]
fn bgra_capture_is_converted_to_bgr() {
    let adb = fake();
    adb.reply_sequence(
        "screencap -d",
        vec![
            Reply::Bytes(raw_capture(3, 2, 5, true)),
            Reply::Bytes(raw_capture(3, 2, 1, false)),
        ],
    );
    let device = adb.client().device(SERIAL);
    let expected: Vec<u8> = (0..2)
        .flat_map(|y| {
            (0..3).flat_map(move |x| {
                let [r, g, b] = pixel(x, y);
                [b, g, r]
            })
        })
        .collect();
    let bgra = device.screencap_raw(Some(7)).unwrap();
    assert_eq!((bgra.width, bgra.height), (3, 2));
    assert_eq!(bgra.data, expected);
    let rgba = device.screencap_raw(Some(7)).unwrap();
    assert_eq!(rgba.data, expected);
    assert_eq!(adb.services()[0], "shell:screencap -d 7");
}

#[test]
fn raw_capture_with_bad_length_is_err() {
    let adb = fake();
    let mut bytes = raw_capture(3, 2, 1, false);
    bytes.truncate(bytes.len() - 5);
    adb.reply("screencap", Reply::Bytes(bytes));
    let err = adb.client().device(SERIAL).screencap_raw(None).unwrap_err();
    assert!(matches!(err, TbError::Image(_) | TbError::Adb(_)), "{err}");
}

#[test]
fn tap_swipe_key_wire_commands() {
    let adb = fake();
    let device = adb.client().device(SERIAL);
    device.tap(Point::new(540, 960)).unwrap();
    device
        .swipe(
            Point::new(100, 1500),
            Point::new(100, 300),
            Duration::from_millis(1500),
        )
        .unwrap();
    device.key(4).unwrap();
    let on_display = device.clone().with_input_display(Some(2));
    on_display.tap(Point::new(1, 2)).unwrap();
    on_display
        .swipe(Point::new(1, 2), Point::new(3, 4), Duration::from_secs(1))
        .unwrap();
    on_display.key(66).unwrap();
    assert_eq!(
        adb.services(),
        vec![
            "shell:input tap 540 960",
            "shell:input swipe 100 1500 100 300 1500",
            "shell:input keyevent 4",
            "shell:input -d 2 tap 1 2",
            "shell:input -d 2 swipe 1 2 3 4 1000",
            "shell:input -d 2 keyevent 66",
        ]
    );
}

#[test]
fn su_wraps_the_command_in_su_dash_c() {
    let adb = fake();
    adb.reply("su -c", Reply::Bytes(b"uid=0(root)\n".to_vec()));
    let out = adb.client().device(SERIAL).su("id").unwrap();
    assert_eq!(out, b"uid=0(root)\n");
    assert_eq!(adb.services(), vec![r#"shell:su -c "id""#]);
}

#[test]
fn offline_device_is_err_not_panic() {
    let adb = FakeAdb::start().with_device(SERIAL, "offline");
    let device = adb.client().device(SERIAL);
    let err = device.shell("echo").unwrap_err();
    assert!(
        matches!(err, TbError::Adb(ref m) if m.contains("device offline")),
        "{err}"
    );
    assert!(device.screencap(None).is_err());
    assert!(device.tap(Point::new(1, 1)).is_err());
    let missing = adb.client().device("nope");
    let err = missing.shell("echo").unwrap_err();
    assert!(err.to_string().contains("not found"), "{err}");
}

#[test]
fn adb_server_fail_reply_is_err() {
    let adb = fake();
    adb.reply("screencap", Reply::Fail("closed".into()));
    let err = adb.client().device(SERIAL).screencap(None).unwrap_err();
    assert!(
        matches!(err, TbError::Adb(ref m) if m.contains("closed")),
        "{err}"
    );
}

#[test]
fn unknown_status_is_err() {
    let adb = fake();
    adb.reply("getprop", Reply::Garbage);
    let err = adb.client().device(SERIAL).shell("getprop").unwrap_err();
    assert!(matches!(err, TbError::Adb(_)), "{err}");
}

#[test]
fn closed_socket_is_err() {
    let adb = fake();
    adb.reply("screencap", Reply::CloseImmediately);
    let err = adb.client().device(SERIAL).screencap(None).unwrap_err();
    assert!(matches!(err, TbError::Adb(_)), "{err}");
}

#[test]
fn truncated_png_is_err() {
    let adb = fake();
    let mut png = png_bytes(40, 30, false, pixel);
    png.truncate(png.len() / 2);
    adb.reply("screencap", Reply::Bytes(png));
    let err = adb.client().device(SERIAL).screencap(None).unwrap_err();
    assert!(matches!(err, TbError::Image(_)), "{err}");
}

#[test]
fn empty_screencap_is_err() {
    let adb = fake();
    adb.reply("screencap", Reply::Bytes(Vec::new()));
    assert!(adb.client().device(SERIAL).screencap(None).is_err());
}

#[test]
fn silent_server_times_out() {
    let adb = fake();
    adb.reply("getprop", Reply::Silent);
    let started = Instant::now();
    let err = adb.client().device(SERIAL).shell("getprop").unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert!(
        matches!(err, TbError::Adb(ref m) if m.contains("timed out")),
        "{err}"
    );
}

#[test]
fn missing_adb_binary_is_err_naming_the_path() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let mut config = AdbConfig::new(&format!("127.0.0.1:{port}"));
    config.timeout = Duration::from_millis(300);
    let bin_dir = std::env::temp_dir().join("tb-adb-missing-bin");
    config.bin_dir = bin_dir.clone();
    let err = AdbClient::connect_with(config).unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, TbError::Adb(_)), "{text}");
    assert!(
        text.contains(&bin_dir.join("adb.exe").display().to_string()),
        "{text}"
    );
}

#[test]
fn default_bin_dir_is_not_the_working_directory() {
    let config = AdbConfig::new("127.0.0.1:5037");
    assert!(config.bin_dir.is_absolute(), "{:?}", config.bin_dir);
    assert!(config.bin_dir.ends_with("bin"));
}

#[test]
fn wrong_aspect_ratio_is_err() {
    let image = Image::new(720, 1600, vec![0; 720 * 1600 * 3]).unwrap();
    let err = fit_to_base_resolution(image).unwrap_err();
    assert!(
        matches!(
            err,
            TbError::Resolution {
                width: 720,
                height: 1600,
                expected_width: 1080,
                expected_height: 1920
            }
        ),
        "{err}"
    );
}

#[test]
fn matching_aspect_ratio_is_scaled_bilinear() {
    let data: Vec<u8> = (0..540 * 960 * 3).map(|i| (i % 251) as u8).collect();
    let image = Image::new(540, 960, data).unwrap();
    let scaled = fit_to_base_resolution(image.clone()).unwrap();
    assert_eq!((scaled.width, scaled.height), (1080, 1920));
    assert_eq!(scaled, tb_vision::resize_bilinear(&image, 1080, 1920));
    let base = Image::new(1080, 1920, vec![7; 1080 * 1920 * 3]).unwrap();
    assert_eq!(fit_to_base_resolution(base.clone()).unwrap(), base);
}

const DUMPSYS_DISPLAY: &str = "\
DisplayViewport{type=INTERNAL, valid=true, isActive=true, displayId=0, uniqueId='local:4619827259835644672', physicalPort=0}
DisplayViewport{type=VIRTUAL, valid=true, isActive=true, displayId=2, uniqueId='local:4619827767814508545', physicalPort=1}
";

const DUMPSYS_WINDOW: &str = "\
Display: mDisplayId=0 rootTasks=1
  Window #0 Window{a com.mumu.launcher/Launcher u0} visible=true
Display: mDisplayId=2 rootTasks=1
  Window #0 Window{b com.farlightgames.pgame.gp.vn/UnityPlayerActivity u0} visible=true
";

#[test]
fn multi_display_target_is_parsed_like_python() {
    let target =
        parse_display_target(DUMPSYS_DISPLAY, DUMPSYS_WINDOW, &["com.farlightgames"]).unwrap();
    assert_eq!(
        target,
        DisplayTarget {
            physical_id: 4619827767814508545,
            logical_id: 2
        }
    );
    assert_eq!(
        parse_display_target(DUMPSYS_DISPLAY, DUMPSYS_WINDOW, &[]),
        None
    );
    let single = "displayId=0, uniqueId='local:1'";
    assert_eq!(
        parse_display_target(single, DUMPSYS_WINDOW, &["com.farlightgames"]),
        None
    );
    assert_eq!(
        parse_display_target(DUMPSYS_DISPLAY, DUMPSYS_WINDOW, &["com.other"]),
        None
    );
}

#[test]
fn resolve_display_target_runs_dumpsys() {
    let adb = fake();
    adb.reply("dumpsys display", Reply::Bytes(DUMPSYS_DISPLAY.into()));
    adb.reply(
        "dumpsys window displays",
        Reply::Bytes(DUMPSYS_WINDOW.into()),
    );
    let target = adb
        .client()
        .device(SERIAL)
        .resolve_display_target(&["com.farlightgames"])
        .unwrap();
    assert_eq!(target.map(|t| t.logical_id), Some(2));
    assert_eq!(
        adb.services(),
        vec!["shell:dumpsys display", "shell:dumpsys window displays"]
    );
}

#[test]
fn wm_size_prefers_override() {
    let adb = fake();
    adb.reply(
        "wm size",
        Reply::Bytes(b"Physical size: 1440x2560\nOverride size: 1080x1920\n".to_vec()),
    );
    assert_eq!(
        adb.client().device(SERIAL).display_size().unwrap(),
        (1080, 1920)
    );
    adb.reply(
        "wm size",
        Reply::Bytes(b"Physical size: 720x1280\n".to_vec()),
    );
    assert_eq!(
        adb.client().device(SERIAL).display_size().unwrap(),
        (720, 1280)
    );
    adb.reply("wm size", Reply::Bytes(b"nothing\n".to_vec()));
    assert!(adb.client().device(SERIAL).display_size().is_err());
}

#[test]
fn retarget_follows_the_game_to_its_new_display() {
    let adb = fake();
    adb.reply("screencap", Reply::Bytes(png_bytes(4, 3, false, pixel)));
    let device = adb.client().device(SERIAL);
    let mut screen = tb_adb::AdbScreen::new(device, tb_adb::AdbScreenOptions::default());
    screen.tap(Point::new(1, 2)).unwrap();
    adb.reply("dumpsys display", Reply::Bytes(DUMPSYS_DISPLAY.into()));
    adb.reply(
        "dumpsys window displays",
        Reply::Bytes(DUMPSYS_WINDOW.into()),
    );
    let target = screen.retarget(&["com.farlightgames"]).unwrap();
    assert_eq!(
        target,
        Some(DisplayTarget {
            physical_id: 4619827767814508545,
            logical_id: 2
        })
    );
    assert_eq!(screen.display(), target);
    assert_eq!(screen.device().input_display(), Some(2));
    screen.tap(Point::new(3, 4)).unwrap();
    let _ = screen.capture();
    adb.reply(
        "dumpsys display",
        Reply::Bytes(b"displayId=0, uniqueId='local:1'".to_vec()),
    );
    assert_eq!(screen.retarget(&["com.farlightgames"]).unwrap(), None);
    assert_eq!(screen.device().input_display(), None);
    screen.tap(Point::new(5, 6)).unwrap();
    let services = adb.services();
    assert_eq!(
        services,
        vec![
            "shell:input tap 1 2",
            "shell:dumpsys display",
            "shell:dumpsys window displays",
            "shell:input -d 2 tap 3 4",
            "shell:screencap -p -d 4619827767814508545",
            "shell:dumpsys display",
            "shell:input tap 5 6",
        ]
    );
}

#[test]
fn connect_device_sends_host_connect() {
    let adb = fake();
    let reply = adb.client().connect_device("127.0.0.1:7555").unwrap();
    assert_eq!(reply, "connected to 127.0.0.1:7555");
    assert!(adb
        .commands()
        .contains(&"host:connect:127.0.0.1:7555".to_string()));
}
