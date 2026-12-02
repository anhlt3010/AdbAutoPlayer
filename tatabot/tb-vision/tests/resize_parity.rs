//! `resize_bilinear` against `cv2.resize` (fixture written by
//! `tests/data/make_resize_fixture.py`): exact equality on every byte.

use std::path::Path;

use serde::Deserialize;
use tb_vision::{resize_bilinear, Image};

#[derive(Deserialize)]
struct Small {
    src_w: u32,
    src_h: u32,
    src: Vec<u8>,
    dst_w: u32,
    dst_h: u32,
    dst: Vec<u8>,
}

#[derive(Deserialize)]
struct Crop {
    crop: String,
    dst_w: u32,
    dst_h: u32,
    fnv1a64: u64,
}

#[derive(Deserialize)]
struct Fixture {
    small: Vec<Small>,
    crops: Vec<Crop>,
}

fn fixture() -> Fixture {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/resize.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn fnv1a64(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[test]
fn small_cases_match_opencv_exactly() {
    for case in fixture().small {
        let src = Image::new(case.src_w, case.src_h, case.src).unwrap();
        let got = resize_bilinear(&src, case.dst_w, case.dst_h);
        assert_eq!((got.width, got.height), (case.dst_w, case.dst_h));
        let diffs = got
            .data
            .iter()
            .zip(&case.dst)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(
            diffs, 0,
            "{}x{} -> {}x{}: {diffs} bytes differ",
            case.src_w, case.src_h, case.dst_w, case.dst_h
        );
    }
}

#[test]
fn golden_crops_at_detector_size_match_opencv_exactly() {
    let crops = Path::new(env!("CARGO_MANIFEST_DIR")).join("../golden/data/crops");
    for case in fixture().crops {
        let src = Image::from_png(&std::fs::read(crops.join(&case.crop)).unwrap()).unwrap();
        let got = resize_bilinear(&src, case.dst_w, case.dst_h);
        assert_eq!(fnv1a64(&got.data), case.fnv1a64, "{}", case.crop);
    }
}
