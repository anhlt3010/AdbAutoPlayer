//! `tb_ocr::cv` against OpenCV 5.0 / pyclipper / shapely (fixture written by
//! `tests/data/make_cv_fixture.py`): exact equality of contours, `minAreaRect`,
//! `boxPoints`, rapidocr's `get_mini_boxes` before and after unclip, and
//! `get_rotate_crop_image` (perspective warp, bicubic, replicated border).

use std::path::Path;

use serde::Deserialize;
use tb_ocr::cv::{self, FPoint, IPoint};
use tb_vision::Image;

#[derive(Deserialize)]
struct ContourCase {
    contour: Vec<[i32; 2]>,
    rect: [f32; 5],
    box_points: Vec<[f32; 2]>,
    mini_box: Vec<[f32; 2]>,
    sside: f64,
    distance: Option<f64>,
    mini_box2: Option<Vec<[f32; 2]>>,
    sside2: Option<f64>,
}

#[derive(Deserialize)]
struct MaskCase {
    w: usize,
    h: usize,
    mask: Vec<u8>,
    contours: Vec<ContourCase>,
}

#[derive(Deserialize)]
struct CropCase {
    quad: [[f32; 2]; 4],
    w: u32,
    h: u32,
    data: Vec<u8>,
}

#[derive(Deserialize)]
struct Fixture {
    masks: Vec<MaskCase>,
    crops: Vec<CropCase>,
}

fn fixture() -> Fixture {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cv.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn pts(v: &[[f32; 2]]) -> Vec<FPoint> {
    v.iter().map(|p| (p[0], p[1])).collect()
}

#[test]
fn contours_match_find_contours() {
    for (m, case) in fixture().masks.iter().enumerate() {
        let got = cv::find_contours(&case.mask, case.w, case.h);
        let want: Vec<Vec<IPoint>> = case
            .contours
            .iter()
            .map(|c| c.contour.iter().map(|p| (p[0], p[1])).collect())
            .collect();
        assert_eq!(got, want, "mask {m}");
    }
}

/// Largest difference of two point lists, relative to the coordinate size.
fn rel_diff(a: &[FPoint], b: &[FPoint]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(p, q)| ((p.0 - q.0).abs() + (p.1 - q.1).abs()) / (1.0 + p.0.abs() + p.1.abs()))
        .fold(0.0, f32::max)
}

/// `minAreaRect` / `boxPoints` / `get_mini_boxes` (before and after unclip) are
/// exact on 106 of the 121 contours (all axis-aligned ones); the other 15 are
/// rotated hulls, mostly the rounded polygons after unclip, where OpenCV 5's
/// rotating calipers round differently in the last float bits (relative
/// difference below 1e-6). The test pins how many and how far.
#[test]
fn rects_and_mini_boxes_match_opencv() {
    const ALLOWED_INEXACT: usize = 15;
    const MAX_REL: f32 = 1e-6;
    let (mut total, mut inexact, mut unclip) = (0usize, Vec::new(), 0usize);
    for case in fixture().masks.iter().flat_map(|m| &m.contours) {
        total += 1;
        let contour: Vec<IPoint> = case.contour.iter().map(|p| (p[0], p[1])).collect();
        let rect = cv::min_area_rect(&contour);
        let got = [
            rect.center.0,
            rect.center.1,
            rect.size.0,
            rect.size.1,
            rect.angle,
        ];
        let (mini, sside) = cv::mini_box(&contour);
        let mut exact = got == case.rect
            && cv::box_points(&rect).to_vec() == pts(&case.box_points)
            && mini.to_vec() == pts(&case.mini_box)
            && f64::from(sside) == case.sside;
        let mut diff = rel_diff(&mini, &pts(&case.mini_box));
        if let (Some(distance), Some(box2), Some(sside2)) =
            (case.distance, &case.mini_box2, case.sside2)
        {
            unclip += 1;
            let ours = cv::unclip_distance(&pts(&case.mini_box), 1.6);
            assert_eq!(ours, distance, "unclip distance of {:?}", case.mini_box);
            let fixture_box: Vec<FPoint> = pts(&case.mini_box);
            let quad: [FPoint; 4] = std::array::from_fn(|i| fixture_box[i]);
            let (mini2, s2) = cv::mini_box(&cv::offset_round(&quad, distance));
            exact &= mini2.to_vec() == pts(box2) && f64::from(s2) == sside2;
            diff = diff.max(rel_diff(&mini2, &pts(box2)));
        }
        if !exact {
            inexact.push((contour.len(), diff));
        }
    }
    assert!(unclip > 20, "only {unclip} unclip cases");
    eprintln!("{} of {total} contours inexact: {inexact:?}", inexact.len());
    assert!(inexact.len() <= ALLOWED_INEXACT, "{inexact:?}");
    assert!(inexact.iter().all(|&(_, d)| d <= MAX_REL), "{inexact:?}");
}

#[test]
fn rotate_crop_matches_get_rotate_crop_image() {
    let crop = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../golden/data/crops/counter__prep_screen_cleared.png");
    let image = Image::from_png(&std::fs::read(crop).unwrap()).unwrap();
    for case in fixture().crops {
        let quad: [FPoint; 4] = std::array::from_fn(|i| (case.quad[i][0], case.quad[i][1]));
        let got = cv::rotate_crop_image(&image, &quad).unwrap();
        assert_eq!((got.width, got.height), (case.w, case.h), "{quad:?}");
        let diffs = got
            .data
            .iter()
            .zip(&case.data)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(diffs, 0, "{quad:?}: {diffs} bytes differ");
    }
}

#[derive(Deserialize)]
struct PolyCase {
    quad: [[f32; 2]; 4],
    pred: Vec<f32>,
    w: usize,
    h: usize,
    poly: Vec<[i32; 2]>,
    mask_w: usize,
    mask_h: usize,
    mask: Vec<u8>,
    score: f64,
}

#[derive(Deserialize)]
struct PolyFixture {
    polys: Vec<PolyCase>,
}

#[test]
fn fill_poly_and_box_score_match_opencv() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cv.json");
    let fx: PolyFixture = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(fx.polys.len() > 40);
    for (i, case) in fx.polys.iter().enumerate() {
        let mut mask = vec![0u8; case.mask_w * case.mask_h];
        let poly: Vec<IPoint> = case.poly.iter().map(|p| (p[0], p[1])).collect();
        cv::fill_poly(&mut mask, case.mask_w, case.mask_h, &poly);
        assert_eq!(mask, case.mask, "case {i}: fillPoly of {poly:?}");
        let quad: [FPoint; 4] = std::array::from_fn(|k| (case.quad[k][0], case.quad[k][1]));
        let score = cv::box_score_fast(&case.pred, case.w, case.h, &quad);
        assert_eq!(score, case.score, "case {i}: box score of {quad:?}");
    }
}
