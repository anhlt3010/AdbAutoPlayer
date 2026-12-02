//! Text detection of rapidocr (`ch_ppocr_det`): `DetPreProcess` (limit type `min`,
//! side 736) and `DBPostProcess` (thresh 0.3, box_thresh 0.5, unclip 1.6, 2x2
//! dilation, fast box score, max 1000 candidates).

use tb_vision::{resize_bilinear, Image};

use crate::cv::{self, FPoint, IPoint};

/// `Det.limit_side_len` of rapidocr's config.
pub const LIMIT_SIDE_LEN: u32 = 736;
const THRESH: f32 = 0.3;
const BOX_THRESH: f64 = 0.5;
const MAX_CANDIDATES: usize = 1000;
const UNCLIP_RATIO: f64 = 1.6;
const MIN_SIZE: f32 = 3.0;
const BOX_SORT_Y_THRESHOLD: f32 = 10.0;

/// Python's `round()` of a float to an integer (half to even).
fn py_round(v: f64) -> i64 {
    v.round_ties_even() as i64
}

/// `DetPreProcess.resize` (limit type `min`): the network input size, a multiple of
/// 32 per side, or `None` when a side would be 0.
pub fn input_size(width: u32, height: u32) -> Option<(u32, u32)> {
    let (w, h) = (f64::from(width), f64::from(height));
    let limit = f64::from(LIMIT_SIDE_LEN);
    let ratio = if width.min(height) < LIMIT_SIDE_LEN {
        if height < width {
            limit / h
        } else {
            limit / w
        }
    } else {
        1.0
    };
    let resize_h = (h * ratio) as i64;
    let resize_w = (w * ratio) as i64;
    let resize_h = py_round(resize_h as f64 / 32.0) * 32;
    let resize_w = py_round(resize_w as f64 / 32.0) * 32;
    if resize_w <= 0 || resize_h <= 0 {
        return None;
    }
    Some((resize_w as u32, resize_h as u32))
}

/// The detector input: resized image normalised to `(x / 255 - 0.5) / 0.5`, CHW, in
/// BGR channel order (rapidocr feeds the OpenCV image as is).
pub fn preprocess(image: &Image, width: u32, height: u32) -> Vec<f32> {
    let resized = resize_bilinear(image, width, height);
    let plane = width as usize * height as usize;
    let mut out = vec![0f32; plane * 3];
    let scale = (1.0f64 / 255.0) as f32;
    for (i, px) in resized.data.as_chunks::<3>().0.iter().enumerate() {
        for c in 0..3 {
            // float32 * weak scalar, then float64 mean/std arrays, then float32
            let v = f32::from(px[c]) * scale;
            out[c * plane + i] = ((f64::from(v) - 0.5) / 0.5) as f32;
        }
    }
    out
}

/// A detected text quadrilateral `[top-left, top-right, bottom-right, bottom-left]`
/// in the coordinates of the detector's source image.
pub type Quad = [FPoint; 4];

/// `box_score_fast`: mean prediction inside the box polygon.
fn box_score_fast(pred: &[f32], w: usize, h: usize, quad: &[FPoint; 4]) -> f64 {
    let clip = |v: f32, hi: usize| (v as i64).clamp(0, hi as i64 - 1);
    let min_x = quad.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max_x = quad.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let min_y = quad.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_y = quad.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    let xmin = clip(min_x.floor(), w);
    let xmax = clip(max_x.ceil(), w);
    let ymin = clip(min_y.floor(), h);
    let ymax = clip(max_y.ceil(), h);
    let mw = (xmax - xmin + 1) as usize;
    let mh = (ymax - ymin + 1) as usize;
    let mut mask = vec![0u8; mw * mh];
    let poly: Vec<IPoint> = quad
        .iter()
        .map(|p| ((p.0 - xmin as f32) as i32, (p.1 - ymin as f32) as i32))
        .collect();
    cv::fill_poly(&mut mask, mw, mh, &poly);
    let (mut sum, mut count) = (0f64, 0usize);
    for y in 0..mh {
        for x in 0..mw {
            if mask[y * mw + x] != 0 {
                sum += f64::from(pred[(ymin as usize + y) * w + xmin as usize + x]);
                count += 1;
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        sum / count as f64
    }
}

/// `DBPostProcess` + `filter_det_res` + `sorted_boxes`: text boxes in the source
/// image (`src_w x src_h`) from the probability map (`map_w x map_h`).
pub fn postprocess(pred: &[f32], map_w: usize, map_h: usize, src_w: u32, src_h: u32) -> Vec<Quad> {
    // segmentation = pred > thresh; 2x2 dilation (anchor at the kernel centre)
    let seg: Vec<u8> = pred.iter().map(|&p| u8::from(p > THRESH)).collect();
    let mut mask = vec![0u8; seg.len()];
    for y in 0..map_h {
        for x in 0..map_w {
            let mut v = seg[y * map_w + x];
            if x > 0 {
                v |= seg[y * map_w + x - 1];
            }
            if y > 0 {
                v |= seg[(y - 1) * map_w + x];
                if x > 0 {
                    v |= seg[(y - 1) * map_w + x - 1];
                }
            }
            mask[y * map_w + x] = v;
        }
    }
    let contours = cv::find_contours(&mask, map_w, map_h);
    let (dest_w, dest_h) = (src_w as f32, src_h as f32);
    let mut boxes: Vec<[IPoint; 4]> = Vec::new();
    for contour in contours.iter().take(MAX_CANDIDATES) {
        let (points, sside) = cv::mini_box(contour);
        if sside < MIN_SIZE {
            continue;
        }
        let score = box_score_fast(pred, map_w, map_h, &points);
        if BOX_THRESH > score {
            continue;
        }
        let distance = cv::unclip_distance(&points, UNCLIP_RATIO);
        let expanded = cv::offset_round(&points, distance);
        if expanded.is_empty() {
            continue;
        }
        let (quad, sside) = cv::mini_box(&expanded);
        if sside < MIN_SIZE + 2.0 {
            continue;
        }
        let (mw, mh) = (map_w as f32, map_h as f32);
        let scaled: [IPoint; 4] = std::array::from_fn(|i| {
            let x = ((quad[i].0 / mw) * dest_w)
                .round_ties_even()
                .clamp(0.0, dest_w);
            let y = ((quad[i].1 / mh) * dest_h)
                .round_ties_even()
                .clamp(0.0, dest_h);
            (x as i32, y as i32)
        });
        boxes.push(scaled);
    }
    let mut quads: Vec<Quad> = boxes
        .iter()
        .filter_map(|b| filter_box(b, src_w, src_h))
        .collect();
    sort_boxes(&mut quads);
    quads
}

/// `order_points_clockwise` + `clip_det_res` + the 3-pixel size filter.
fn filter_box(points: &[IPoint; 4], img_w: u32, img_h: u32) -> Option<Quad> {
    // np.argsort is not stable on every CPU; ties only occur for degenerate boxes.
    let mut by_x: Vec<IPoint> = points.to_vec();
    by_x.sort_by_key(|p| p.0);
    let mut left = [by_x[0], by_x[1]];
    let mut right = [by_x[2], by_x[3]];
    left.sort_by_key(|p| p.1);
    right.sort_by_key(|p| p.1);
    let ordered = [left[0], right[0], right[1], left[1]];
    let quad: Quad = std::array::from_fn(|i| {
        let (x, y) = ordered[i];
        (
            (x as f32).max(0.0).min(img_w as f32 - 1.0).trunc(),
            (y as f32).max(0.0).min(img_h as f32 - 1.0).trunc(),
        )
    });
    let rect_w = cv::norm32(quad[0], quad[1]) as i64;
    let rect_h = cv::norm32(quad[0], quad[3]) as i64;
    if rect_w <= 3 || rect_h <= 3 {
        return None;
    }
    Some(quad)
}

/// `TextDetector.sorted_boxes`: top to bottom (stable on the first point's y), lines
/// split where consecutive y differ by 10 or more, left to right inside a line.
fn sort_boxes(quads: &mut Vec<Quad>) {
    quads.sort_by(|a, b| a[0].1.total_cmp(&b[0].1));
    let mut line = 0u32;
    let mut keyed: Vec<(u32, f32, Quad)> = Vec::with_capacity(quads.len());
    for (i, q) in quads.iter().enumerate() {
        if i > 0 && q[0].1 - quads[i - 1][0].1 >= BOX_SORT_Y_THRESHOLD {
            line += 1;
        }
        keyed.push((line, q[0].0, *q));
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    *quads = keyed.into_iter().map(|k| k.2).collect();
}
