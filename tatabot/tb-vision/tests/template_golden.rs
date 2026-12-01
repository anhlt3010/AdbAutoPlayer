//! Parity with the Python bot's `TemplateMatcher` (golden data of Task 2).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use tb_core::{BoxRegion, Confidence, Point};
use tb_vision::{find_all, find_template, Image, MatchMode};

const SCORE_TOLERANCE: f64 = 1e-4;

#[derive(Debug, Deserialize)]
struct GoldenMatch {
    x: i32,
    y: i32,
    confidence: f64,
}

#[derive(Debug, Deserialize)]
struct Case {
    id: String,
    screenshot: String,
    template: String,
    kind: String,
    match_mode: String,
    grayscale: bool,
    threshold: f64,
    found: bool,
    x: Option<i32>,
    y: Option<i32>,
    confidence: Option<f64>,
    best_confidence: Option<f64>,
    matches: Option<Vec<GoldenMatch>>,
}

fn tatabot_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn load(path: &Path) -> Image {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    Image::from_png(&bytes).unwrap()
}

fn mode_of(name: &str) -> MatchMode {
    match name {
        "best" => MatchMode::Best,
        "top_left" => MatchMode::TopLeft,
        other => panic!("unknown match mode {other}"),
    }
}

struct Tracker {
    worst: f64,
    worst_id: String,
    compared: usize,
    failures: Vec<String>,
}

impl Tracker {
    fn score(&mut self, id: &str, ours: f32, golden: f64) {
        let err = (f64::from(ours) - golden).abs();
        self.compared += 1;
        if err > self.worst {
            self.worst = err;
            self.worst_id = id.to_string();
        }
        if err >= SCORE_TOLERANCE {
            self.failures.push(format!(
                "{id}: score {ours} vs golden {golden} (err {err:e})"
            ));
        }
    }
}

#[test]
fn golden_scores_within_1e4() {
    let root = tatabot_dir();
    let data = root.join("golden/data");
    let tpl_dir =
        root.join("../src-tauri/src-python/adb_auto_player/games/clash_of_critters/templates");
    let cases: Vec<Case> =
        serde_json::from_str(&std::fs::read_to_string(data.join("templates.json")).unwrap())
            .unwrap();
    assert!(cases.len() > 400, "golden data looks truncated");

    let mut images: HashMap<PathBuf, Image> = HashMap::new();
    let mut t = Tracker {
        worst: 0.0,
        worst_id: String::new(),
        compared: 0,
        failures: Vec::new(),
    };

    for case in &cases {
        let base_path = data.join("screens").join(&case.screenshot);
        let tpl_path = tpl_dir.join(&case.template);
        for p in [&base_path, &tpl_path] {
            if !images.contains_key(p) {
                images.insert(p.clone(), load(p));
            }
        }
        let base = &images[&base_path];
        let tpl = &images[&tpl_path];
        let threshold = Confidence(case.threshold as f32);

        if case.kind == "all" {
            let hits = find_all(base, tpl, threshold, case.grayscale, 10).unwrap();
            let golden = case.matches.as_ref().unwrap();
            if hits.len() != golden.len() {
                t.failures.push(format!(
                    "{}: {} hits vs golden {}",
                    case.id,
                    hits.len(),
                    golden.len()
                ));
                continue;
            }
            for (hit, g) in hits.iter().zip(golden) {
                // The golden x/y are the Python `MatchResult.x/y`: the box centre.
                let centre = hit.region.center();
                if (centre.x, centre.y) != (g.x, g.y) {
                    t.failures.push(format!(
                        "{}: hit centre {centre:?} vs golden ({}, {})",
                        case.id, g.x, g.y
                    ));
                }
                t.score(&case.id, hit.confidence.0, g.confidence);
            }
            continue;
        }

        let hit = find_template(
            base,
            tpl,
            mode_of(&case.match_mode),
            threshold,
            case.grayscale,
        )
        .unwrap();
        if hit.is_some() != case.found {
            t.failures.push(format!(
                "{}: found={} vs golden {}",
                case.id,
                hit.is_some(),
                case.found
            ));
        }
        if let (Some(hit), true) = (&hit, case.found) {
            let golden_xy = (case.x.unwrap(), case.y.unwrap());
            // The golden x/y are the Python `MatchResult.x/y`: the box centre.
            let centre = hit.region.center();
            let ours = (centre.x, centre.y);
            if ours != golden_xy {
                t.failures
                    .push(format!("{}: at {ours:?} vs golden {golden_xy:?}", case.id));
            }
            assert_eq!(
                (hit.region.width, hit.region.height),
                (tpl.width as i32, tpl.height as i32)
            );
            t.score(&case.id, hit.confidence.0, case.confidence.unwrap());
        }

        let floor =
            find_template(base, tpl, MatchMode::Best, Confidence(0.0), case.grayscale).unwrap();
        match (floor, case.best_confidence) {
            (Some(f), Some(g)) => t.score(&format!("{} (best)", case.id), f.confidence.0, g),
            (None, None) => {}
            (ours, golden) => t.failures.push(format!(
                "{}: best {:?} vs golden {golden:?}",
                case.id,
                ours.map(|f| f.confidence.0)
            )),
        }
    }

    println!(
        "compared {} scores over {} cases; worst error {:e} at {}",
        t.compared,
        cases.len(),
        t.worst,
        t.worst_id
    );
    assert!(
        t.failures.is_empty(),
        "{} failures:\n{}",
        t.failures.len(),
        t.failures.join("\n")
    );
}

fn solid(width: u32, height: u32, bgr: [u8; 3]) -> Image {
    Image::new(width, height, bgr.repeat((width * height) as usize)).unwrap()
}

/// A deterministic textured image.
fn noise(width: u32, height: u32, seed: u32) -> Image {
    let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    let mut data = Vec::with_capacity((width * height * 3) as usize);
    for _ in 0..width * height * 3 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        data.push((state >> 24) as u8);
    }
    Image::new(width, height, data).unwrap()
}

/// Copies `src` into `dst` with its top-left corner at (x, y).
fn paste(dst: &mut Image, src: &Image, x: u32, y: u32) {
    let (dw, sw) = (dst.width as usize, src.width as usize);
    for row in 0..src.height as usize {
        let d = ((y as usize + row) * dw + x as usize) * 3;
        let s = row * sw * 3;
        dst.data[d..d + sw * 3].copy_from_slice(&src.data[s..s + sw * 3]);
    }
}

#[test]
fn template_larger_than_base_is_err() {
    let base = noise(40, 30, 1);
    let best = MatchMode::Best;
    assert!(find_template(&base, &noise(41, 10, 2), best, Confidence(0.9), false).is_err());
    assert!(find_template(&base, &noise(10, 31, 2), best, Confidence(0.9), true).is_err());
    assert!(find_all(&base, &noise(41, 31, 2), Confidence(0.9), false, 10).is_err());
    // Equal size is fine (one window).
    let same = find_template(&base, &base, best, Confidence(0.9), false)
        .unwrap()
        .unwrap();
    assert_eq!(same.region.top_left, Point::new(0, 0));
    assert!((same.confidence.0 - 1.0).abs() < 1e-5);
}

#[test]
fn empty_crop_is_err() {
    let base = noise(40, 30, 1);
    assert!(base.crop(BoxRegion::new(Point::new(0, 0), 0, 10)).is_err());
    assert!(base.crop(BoxRegion::new(Point::new(0, 0), 10, -1)).is_err());
    assert!(base
        .crop(BoxRegion::new(Point::new(35, 0), 10, 10))
        .is_err());
    assert!(base
        .crop(BoxRegion::new(Point::new(-1, 0), 10, 10))
        .is_err());
    let crop = base.crop(BoxRegion::new(Point::new(5, 7), 10, 4)).unwrap();
    assert_eq!((crop.width, crop.height), (10, 4));
    let at = (7 * 40 + 5) * 3;
    assert_eq!(&crop.data[..3], &base.data[at..at + 3]);
}

#[test]
fn bad_buffers_are_err() {
    assert!(Image::new(2, 2, vec![0; 11]).is_err());
    assert!(Image::from_png(b"not a png").is_err());
}

fn encode_png(width: u32, height: u32, color: image::ExtendedColorType, data: &[u8]) -> Vec<u8> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(data, width, height, color)
        .unwrap();
    out
}

#[test]
fn bgra_and_bgr_channels_are_normalised() {
    // Same pixels stored as RGB and as RGBA (alpha varies): both load as identical BGR8.
    let (w, h) = (24u32, 16u32);
    let src = noise(w, h, 7);
    let rgb: Vec<u8> = src
        .data
        .chunks(3)
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let rgba: Vec<u8> = src
        .data
        .chunks(3)
        .enumerate()
        .flat_map(|(i, p)| [p[2], p[1], p[0], (i * 37 % 256) as u8])
        .collect();
    let from_rgb =
        Image::from_png(&encode_png(w, h, image::ExtendedColorType::Rgb8, &rgb)).unwrap();
    let from_rgba =
        Image::from_png(&encode_png(w, h, image::ExtendedColorType::Rgba8, &rgba)).unwrap();
    assert_eq!(from_rgb, src, "RGB png must load as BGR");
    assert_eq!(from_rgba, src, "alpha must be dropped, colour kept");

    // A template cut from an RGBA png is found in a screen loaded from an RGB png.
    let tpl = from_rgba
        .crop(BoxRegion::new(Point::new(6, 4), 8, 6))
        .unwrap();
    for gray in [false, true] {
        let hit = find_template(&from_rgb, &tpl, MatchMode::Best, Confidence(0.9), gray)
            .unwrap()
            .unwrap();
        assert_eq!(hit.region.top_left, Point::new(6, 4));
    }

    // Grey png expands to three equal channels (as cv2.IMREAD_COLOR does).
    let grey: Vec<u8> = (0..w * h).map(|i| (i * 5 % 256) as u8).collect();
    let from_grey =
        Image::from_png(&encode_png(w, h, image::ExtendedColorType::L8, &grey)).unwrap();
    assert!(from_grey
        .data
        .chunks(3)
        .zip(&grey)
        .all(|(p, g)| p == [*g, *g, *g]));

    // 16-bit png: high byte, as libpng's strip_16 in cv2.IMREAD_COLOR.
    let rgb16: Vec<u8> = [0x12u16, 0xff, 0x80, 0x01, 0x00, 0x7f]
        .iter()
        .flat_map(|b| ((b << 8) | 0xff).to_ne_bytes())
        .collect();
    let from16 =
        Image::from_png(&encode_png(2, 1, image::ExtendedColorType::Rgb16, &rgb16)).unwrap();
    assert_eq!(from16.data, vec![0x80, 0xff, 0x12, 0x7f, 0x00, 0x01]);
}

#[test]
fn grayscale_uses_opencv_bgr2gray_weights() {
    // cv2 5.0 COLOR_BGR2GRAY on 8-bit, checked exhaustively over all 2^24 colours:
    // (3735*B + 19235*G + 9798*R + 16384) >> 15.
    let px = Image::new(4, 1, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 10, 200, 77]).unwrap();
    assert_eq!(px.to_gray(), vec![29, 150, 76, 142]);
    // Values where the 14-bit formula of OpenCV 4 differs from 5.0 (cv2 output).
    // The 14-bit formula would give [158, 217, 170, 64].
    let probe = Image::new(
        4,
        1,
        vec![113, 244, 8, 95, 239, 222, 207, 236, 28, 225, 11, 105],
    )
    .unwrap();
    assert_eq!(probe.to_gray(), vec![159, 218, 171, 63]);
}

#[test]
fn find_all_suppresses_close_matches() {
    let mut base = noise(120, 80, 3);
    let pattern = noise(12, 10, 99);
    // Two copies 6 px apart (the second overwrites part of the first) and one far away.
    for &(x, y) in &[(10, 10), (16, 10), (70, 50)] {
        paste(&mut base, &pattern, x, y);
    }
    let all = find_all(&base, &pattern, Confidence(0.3), false, 10).unwrap();
    let points: Vec<_> = all.iter().map(|m| m.region.top_left).collect();
    assert!(points.contains(&Point::new(16, 10)), "{points:?}");
    assert!(points.contains(&Point::new(70, 50)), "{points:?}");
    assert!(
        !points.contains(&Point::new(10, 10)),
        "close match not suppressed: {points:?}"
    );
    for w in all.windows(2) {
        assert!(
            w[0].confidence.0 >= w[1].confidence.0,
            "not score-descending"
        );
    }
    for (i, a) in points.iter().enumerate() {
        for b in &points[..i] {
            let (dx, dy) = (a.x - b.x, a.y - b.y);
            assert!(
                dx * dx + dy * dy >= 100,
                "{a:?} and {b:?} closer than 10 px"
            );
        }
    }
    // Without suppression the partial copy at (10, 10) is reported too.
    let raw = find_all(&base, &pattern, Confidence(0.3), false, 0).unwrap();
    let raw_points: Vec<_> = raw.iter().map(|m| m.region.top_left).collect();
    assert!(raw_points.contains(&Point::new(10, 10)), "{raw_points:?}");
}

#[test]
fn flat_template_scores_one_everywhere() {
    // OpenCV: a template with zero variance gives a result of all ones.
    let base = noise(30, 20, 5);
    let tpl = solid(5, 4, [40, 40, 40]);
    let hit = find_template(&base, &tpl, MatchMode::Best, Confidence(0.9), false)
        .unwrap()
        .unwrap();
    assert_eq!(hit.region.top_left, Point::new(0, 0));
    assert_eq!(hit.confidence.0, 1.0);
    let bottom_right = find_template(&base, &tpl, MatchMode::BottomRight, Confidence(0.9), true)
        .unwrap()
        .unwrap();
    assert_eq!(bottom_right.region.top_left, Point::new(25, 16));
}

#[test]
fn flat_region_scores_zero() {
    // OpenCV: a window with zero variance gives 0 (not NaN) for a textured template.
    let mut base = solid(30, 20, [200, 10, 90]);
    let tpl = noise(6, 5, 11);
    let none = find_template(&base, &tpl, MatchMode::Best, Confidence(0.0), false)
        .unwrap()
        .unwrap();
    assert_eq!(none.confidence.0, 0.0);
    assert_eq!(none.region.top_left, Point::new(0, 0));
    paste(&mut base, &tpl, 20, 12);
    let hit = find_template(&base, &tpl, MatchMode::Best, Confidence(0.99), false)
        .unwrap()
        .unwrap();
    assert_eq!(hit.region.top_left, Point::new(20, 12));
}

#[test]
fn match_modes_pick_the_right_corner() {
    let mut base = noise(100, 100, 21);
    let tpl = noise(8, 8, 77);
    for &(x, y) in &[(10, 20), (60, 20), (10, 70), (60, 70)] {
        paste(&mut base, &tpl, x, y);
    }
    let at = |mode| {
        find_template(&base, &tpl, mode, Confidence(0.95), false)
            .unwrap()
            .unwrap()
            .region
            .top_left
    };
    assert_eq!(at(MatchMode::Best).y % 50, 20);
    assert_eq!(at(MatchMode::TopLeft), Point::new(10, 20));
    assert_eq!(at(MatchMode::TopRight), Point::new(60, 20));
    assert_eq!(at(MatchMode::BottomLeft), Point::new(10, 70));
    assert_eq!(at(MatchMode::BottomRight), Point::new(60, 70));
    assert_eq!(at(MatchMode::LeftTop), Point::new(10, 20));
    assert_eq!(at(MatchMode::LeftBottom), Point::new(10, 70));
    assert_eq!(at(MatchMode::RightTop), Point::new(60, 20));
    assert_eq!(at(MatchMode::RightBottom), Point::new(60, 70));
}

/// Brute-force TM_CCOEFF_NORMED (colour, channels summed) of every window.
fn brute_force(base: &Image, tpl: &Image) -> Vec<f64> {
    let (bw, tw, th) = (base.width as usize, tpl.width as usize, tpl.height as usize);
    let n = (tw * th) as f64;
    let px = |img: &Image, w: usize, x: usize, y: usize, c: usize| {
        f64::from(img.data[(y * w + x) * 3 + c])
    };
    let mut out = Vec::new();
    for y in 0..=base.height as usize - th {
        for x in 0..=bw - tw {
            let (mut num, mut wv, mut tv) = (0.0_f64, 0.0_f64, 0.0_f64);
            for c in 0..3 {
                let (mut sw, mut st) = (0.0, 0.0);
                for j in 0..th {
                    for i in 0..tw {
                        sw += px(base, bw, x + i, y + j, c);
                        st += px(tpl, tw, i, j, c);
                    }
                }
                let (mw, mt) = (sw / n, st / n);
                for j in 0..th {
                    for i in 0..tw {
                        let a = px(base, bw, x + i, y + j, c) - mw;
                        let b = px(tpl, tw, i, j, c) - mt;
                        num += a * b;
                        wv += a * a;
                        tv += b * b;
                    }
                }
            }
            out.push(num / (wv * tv).sqrt());
        }
    }
    out
}

#[test]
fn scores_agree_with_the_direct_definition() {
    for (bw, bh, tw, th) in [(37, 29, 11, 7), (50, 40, 3, 3), (64, 33, 30, 20)] {
        let base = noise(bw, bh, bw + tw);
        let tpl = noise(tw, th, 1000 + th);
        let reference = brute_force(&base, &tpl);
        let rw = (bw - tw + 1) as usize;
        let all = find_all(&base, &tpl, Confidence(0.0), false, 0).unwrap();
        // Every window with a non-negative score is reported, each within 1e-5.
        let expected = reference.iter().filter(|s| **s >= 0.0).count();
        assert_eq!(all.len(), expected);
        for m in &all {
            let p = m.region.top_left;
            let r = reference[p.y as usize * rw + p.x as usize];
            assert!(
                (f64::from(m.confidence.0) - r).abs() < 1e-5,
                "{p:?}: {} vs {r}",
                m.confidence.0
            );
        }
    }
}

/// Timing of `find_template` on a full screen; run with
/// `cargo test --release -p tb-vision --test template_golden -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_find_template_full_screen() {
    let base = noise(1080, 1920, 1);
    // Small, the median Clash of Critters template, large, and the widest one.
    for (w, h) in [(60i32, 60i32), (315, 75), (400, 300), (990, 145)] {
        let tpl = base
            .crop(BoxRegion::new(Point::new(60, 900), w, h))
            .unwrap();
        for gray in [false, true] {
            // Warm-up (FFT planning), then timed runs.
            find_template(&base, &tpl, MatchMode::Best, Confidence(0.9), gray).unwrap();
            let runs = 5;
            let start = std::time::Instant::now();
            for _ in 0..runs {
                let hit = find_template(&base, &tpl, MatchMode::Best, Confidence(0.9), gray)
                    .unwrap()
                    .unwrap();
                assert_eq!(hit.region.top_left, Point::new(60, 900));
            }
            println!(
                "1080x1920 base, {w}x{h} template, grayscale={gray}: {:.1} ms per find_template",
                start.elapsed().as_secs_f64() * 1000.0 / f64::from(runs)
            );
        }
    }
}
