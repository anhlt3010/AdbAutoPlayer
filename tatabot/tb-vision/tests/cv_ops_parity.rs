use std::path::Path;

use serde::Deserialize;
use tb_vision::{
    bgr_to_hsv, flood_fill_mask, match_template_f32, match_template_masked, resize_area,
    resize_area_f32, Image, Raster,
};

#[derive(Deserialize)]
struct Hsv {
    bgr: String,
    hsv: String,
}

#[derive(Deserialize)]
struct AreaU8 {
    src_w: usize,
    src_h: usize,
    channels: usize,
    src: String,
    dst_w: usize,
    dst_h: usize,
    dst: String,
}

#[derive(Deserialize)]
struct AreaF32 {
    src_w: usize,
    src_h: usize,
    src: Vec<f32>,
    dst_w: usize,
    dst_h: usize,
    dst: Vec<f32>,
}

#[derive(Deserialize)]
struct MatchF32 {
    base_w: usize,
    base_h: usize,
    base: Vec<f32>,
    tpl_w: usize,
    tpl_h: usize,
    tpl: Vec<f32>,
    scores: Vec<Option<f32>>,
}

#[derive(Deserialize)]
struct MatchMasked {
    base_w: usize,
    base_h: usize,
    base: String,
    tpl_w: usize,
    tpl_h: usize,
    tpl: String,
    mask: String,
    scores: Vec<Option<f32>>,
}

#[derive(Deserialize)]
struct Flood {
    width: usize,
    height: usize,
    image: String,
    tolerance: u8,
    seeds: Vec<[usize; 2]>,
    mask: String,
}

#[derive(Deserialize)]
struct Border {
    width: usize,
    height: usize,
    src: String,
    pad: [usize; 4],
    replicate: String,
    constant: String,
}

#[derive(Deserialize)]
struct Fixture {
    hsv: Hsv,
    area_u8: Vec<AreaU8>,
    area_f32: Vec<AreaF32>,
    match_f32: Vec<MatchF32>,
    match_masked: Vec<MatchMasked>,
    flood: Vec<Flood>,
    border: Vec<Border>,
}

const FLOAT_TOLERANCE: f32 = 1e-5;

fn fixture() -> Fixture {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cv_ops.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn assert_scores(got: &[f32], expected: &[Option<f32>], what: &str) {
    assert_eq!(got.len(), expected.len(), "{what}: length");
    for (i, (g, e)) in got.iter().zip(expected).enumerate() {
        match e {
            Some(e) => assert!(
                (g - e).abs() <= FLOAT_TOLERANCE,
                "{what}: score {i} is {g}, OpenCV {e}"
            ),
            None => assert!(
                !g.is_finite(),
                "{what}: score {i} is {g}, OpenCV not finite"
            ),
        }
    }
}

#[test]
fn hsv_matches_opencv_exactly() {
    let fx = fixture().hsv;
    let bgr = unhex(&fx.bgr);
    let image = Image::new((bgr.len() / 3) as u32, 1, bgr).unwrap();
    let hsv = bgr_to_hsv(&image);
    assert_eq!(
        (hsv.width, hsv.height, hsv.channels),
        (image.width as usize, 1, 3)
    );
    assert_eq!(hsv.data, unhex(&fx.hsv));
}

#[test]
fn area_resize_u8_matches_opencv_exactly() {
    for case in fixture().area_u8 {
        let src = Raster::new(case.src_w, case.src_h, case.channels, unhex(&case.src)).unwrap();
        let got = resize_area(&src, case.dst_w, case.dst_h);
        assert_eq!(
            (got.width, got.height, got.channels),
            (case.dst_w, case.dst_h, case.channels)
        );
        let expected = unhex(&case.dst);
        let diffs = got
            .data
            .iter()
            .zip(&expected)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(
            diffs, 0,
            "{}x{}x{} -> {}x{}: {diffs} bytes differ",
            case.src_w, case.src_h, case.channels, case.dst_w, case.dst_h
        );
    }
}

#[test]
fn area_resize_f32_matches_opencv_exactly() {
    for case in fixture().area_f32 {
        let src = Raster::new(case.src_w, case.src_h, 1, case.src).unwrap();
        let got = resize_area_f32(&src, case.dst_w, case.dst_h);
        assert_eq!((got.width, got.height), (case.dst_w, case.dst_h));
        assert_eq!(got.data, case.dst, "{}x{}", case.src_w, case.src_h);
    }
}

#[test]
fn float_template_matching_matches_opencv() {
    for case in fixture().match_f32 {
        let base = Raster::new(case.base_w, case.base_h, 1, case.base).unwrap();
        let tpl = Raster::new(case.tpl_w, case.tpl_h, 1, case.tpl).unwrap();
        let got = match_template_f32(&base, &tpl).unwrap();
        assert_eq!(
            (got.width, got.height),
            (case.base_w - case.tpl_w + 1, case.base_h - case.tpl_h + 1)
        );
        assert_scores(
            &got.data,
            &case.scores,
            &format!("f32 {}x{}", case.base_w, case.base_h),
        );
    }
}

#[test]
fn masked_template_matching_matches_opencv() {
    for case in fixture().match_masked {
        let base = Raster::new(case.base_w, case.base_h, 3, unhex(&case.base)).unwrap();
        let tpl = Raster::new(case.tpl_w, case.tpl_h, 3, unhex(&case.tpl)).unwrap();
        let mask: Vec<bool> = unhex(&case.mask).iter().map(|&m| m > 0).collect();
        let got = match_template_masked(&base, &tpl, &mask).unwrap();
        assert_eq!(
            (got.width, got.height),
            (case.base_w - case.tpl_w + 1, case.base_h - case.tpl_h + 1)
        );
        assert_scores(
            &got.data,
            &case.scores,
            &format!("masked {}x{}", case.base_w, case.base_h),
        );
    }
}

#[test]
fn flood_fill_mask_matches_opencv_exactly() {
    for case in fixture().flood {
        let image = Raster::new(case.width, case.height, 3, unhex(&case.image)).unwrap();
        let mut mask = Raster::new(
            case.width + 2,
            case.height + 2,
            1,
            vec![0u8; (case.width + 2) * (case.height + 2)],
        )
        .unwrap();
        for [x, y] in case.seeds {
            if mask.data[(y + 1) * mask.width + x + 1] == 0 {
                flood_fill_mask(&image, &mut mask, x, y, case.tolerance);
            }
        }
        let expected = unhex(&case.mask);
        let diffs = mask
            .data
            .iter()
            .zip(&expected)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(
            diffs, 0,
            "{}x{}: {diffs} mask bytes differ",
            case.width, case.height
        );
    }
}

#[test]
fn borders_match_opencv_exactly() {
    for case in fixture().border {
        let src = Raster::new(case.width, case.height, 3, unhex(&case.src)).unwrap();
        let [top, bottom, left, right] = case.pad;
        assert_eq!(
            src.pad_replicate(top, bottom, left, right).data,
            unhex(&case.replicate)
        );
        assert_eq!(
            src.pad_constant(top, bottom, left, right, 0).data,
            unhex(&case.constant)
        );
    }
}

#[test]
fn png_round_trip_keeps_pixels_and_alpha_decodes_unchanged() {
    let data: Vec<u8> = (0..4 * 3 * 3).map(|v| (v * 7 % 256) as u8).collect();
    let image = Image::new(4, 3, data).unwrap();
    let png = image.to_png().unwrap();
    assert_eq!(Image::from_png(&png).unwrap(), image);
    let raster = Raster::from_png_unchanged(&png).unwrap();
    assert_eq!((raster.width, raster.height, raster.channels), (4, 3, 3));
    assert_eq!(raster.data, image.data);
    assert!(Raster::from_png_unchanged(b"junk").is_err());
}
