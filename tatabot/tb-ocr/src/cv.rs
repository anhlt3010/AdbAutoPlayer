//! Ports of the OpenCV, pyclipper and shapely routines that rapidocr's text detector
//! uses, written to reproduce their arithmetic (same float widths and operation
//! order) so the boxes come out identical.
//!
//! Each routine has a parity test against a fixture recorded from the Python
//! libraries (`tests/data/make_cv_fixture.py`).

use tb_vision::Image;

/// A point with integer coordinates `(x, y)`.
pub type IPoint = (i32, i32);
/// A point with `f32` coordinates `(x, y)` (OpenCV `Point2f`).
pub type FPoint = (f32, f32);

// ---------------------------------------------------------------------------------
// findContours (RETR_LIST, CHAIN_APPROX_SIMPLE)
// ---------------------------------------------------------------------------------

/// Direction steps of OpenCV's chain codes (0 = right, counter-clockwise, y down).
const CODE_DELTAS: [IPoint; 8] = [
    (1, 0),
    (1, -1),
    (0, -1),
    (-1, -1),
    (-1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// Mark of a border pixel whose right neighbour is background (`nbd | -128`).
const RIGHT_BOUND: i8 = 2 | -128;
/// Mark of any other border pixel.
const VISITED: i8 = 2;

/// `cv2.findContours(mask, cv2.RETR_LIST, cv2.CHAIN_APPROX_SIMPLE)` on a binary mask
/// (`mask[y * width + x] != 0` is foreground). Outer borders and hole borders are
/// traced with Suzuki-Abe border following as OpenCV does (8-connected foreground,
/// image padded with one background pixel) and returned in OpenCV's order.
///
/// # Panics
///
/// When `mask.len() != width * height`.
pub fn find_contours(mask: &[u8], width: usize, height: usize) -> Vec<Vec<IPoint>> {
    assert_eq!(mask.len(), width * height, "mask size");
    let stride = width + 2;
    let mut img = vec![0i8; stride * (height + 2)];
    for y in 0..height {
        for x in 0..width {
            if mask[y * width + x] != 0 {
                img[(y + 1) * stride + x + 1] = 1;
            }
        }
    }
    let s = stride as isize;
    let mut deltas = [
        1,
        -s + 1,
        -s,
        -s - 1,
        -1,
        s - 1,
        s,
        s + 1,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    for i in 0..8 {
        deltas[i + 8] = deltas[i];
    }

    let mut contours = Vec::new();
    for y in 1..=height {
        let mut prev: i8 = 0;
        let mut x = 1;
        while x <= width {
            let p = img[y * stride + x];
            if p == prev {
                x += 1;
                continue;
            }
            let outer = prev == 0 && p == 1;
            let hole = !outer && p == 0 && prev >= 1;
            if outer || hole {
                let start_x = if hole { x - 1 } else { x };
                let origin = (start_x as i32 - 1, y as i32 - 1);
                contours.push(trace_border(
                    &mut img,
                    &deltas,
                    y * stride + start_x,
                    origin,
                    hole,
                ));
                // OpenCV resumes after the start pixel with `prev` re-read from the
                // (now labelled) image.
                prev = img[y * stride + x];
            } else {
                prev = p;
            }
            x += 1;
        }
    }
    // RETR_LIST links every new contour in front of the previous ones.
    contours.reverse();
    contours
}

/// `icvFetchContour` with `CHAIN_APPROX_SIMPLE`: follows one border from `start`.
fn trace_border(
    img: &mut [i8],
    deltas: &[isize; 16],
    start: usize,
    origin: IPoint,
    hole: bool,
) -> Vec<IPoint> {
    let at = |i: usize, d: isize| i.wrapping_add_signed(d);
    let i0 = start;
    let mut points = Vec::new();
    let s_end0: usize = if hole { 0 } else { 4 };
    let mut s = s_end0;
    let mut i1;
    loop {
        s = (s + 7) & 7;
        i1 = at(i0, deltas[s]);
        if img[i1] != 0 || s == s_end0 {
            break;
        }
    }
    if s == s_end0 {
        // single pixel
        img[i0] = RIGHT_BOUND;
        points.push(origin);
        return points;
    }
    let mut pt = origin;
    let mut i3 = i0;
    let mut prev_s = s ^ 4;
    loop {
        let s_end = s;
        let mut i4 = i3;
        while s < 15 {
            s += 1;
            i4 = at(i3, deltas[s]);
            if img[i4] != 0 {
                break;
            }
        }
        s &= 7;
        if s.wrapping_sub(1) < s_end {
            img[i3] = RIGHT_BOUND;
        } else if img[i3] == 1 {
            img[i3] = VISITED;
        }
        if s != prev_s {
            points.push(pt);
            prev_s = s;
        }
        pt.0 += CODE_DELTAS[s].0;
        pt.1 += CODE_DELTAS[s].1;
        if i4 == i0 && i3 == i1 {
            break;
        }
        i3 = i4;
        s = (s + 4) & 7;
    }
    points
}

// ---------------------------------------------------------------------------------
// convexHull (Sklansky), minAreaRect (rotating calipers), boxPoints
// ---------------------------------------------------------------------------------

fn sign(v: i64) -> i32 {
    (v > 0) as i32 - (v < 0) as i32
}

/// One chain of OpenCV's Sklansky scan over the x-sorted points (`order` indexes
/// `pts`); returns the stack (indices into `order`).
fn sklansky(
    pts: &[IPoint],
    order: &[usize],
    start: usize,
    end: usize,
    nsign: i32,
    sign2: i32,
) -> Vec<usize> {
    let p = |i: usize| pts[order[i]];
    let incr: isize = if end > start { 1 } else { -1 };
    let mut stack = vec![0usize; order.len() + 2];
    if start == end || p(start) == p(end) {
        stack[0] = start;
        stack.truncate(1);
        return stack;
    }
    let mut pprev = start;
    let mut pcur = start.wrapping_add_signed(incr);
    let mut pnext = pcur.wrapping_add_signed(incr);
    let mut size = 3usize;
    stack[0] = pprev;
    stack[1] = pcur;
    stack[2] = pnext;
    let after_end = end.wrapping_add_signed(incr);
    while pnext != after_end {
        let cury = p(pcur).1;
        let nexty = p(pnext).1;
        let by = i64::from(nexty) - i64::from(cury);
        if sign(by) != nsign {
            let ax = i64::from(p(pcur).0) - i64::from(p(pprev).0);
            let bx = i64::from(p(pnext).0) - i64::from(p(pcur).0);
            let ay = i64::from(cury) - i64::from(p(pprev).1);
            let convexity = ay * bx - ax * by;
            if sign(convexity) == sign2 && (ax != 0 || ay != 0) {
                pprev = pcur;
                pcur = pnext;
                pnext = pnext.wrapping_add_signed(incr);
                stack[size] = pnext;
                size += 1;
            } else if pprev == start {
                pcur = pnext;
                stack[1] = pcur;
                pnext = pnext.wrapping_add_signed(incr);
                stack[2] = pnext;
            } else {
                stack[size - 2] = pnext;
                pcur = pprev;
                pprev = stack[size - 4];
                size -= 1;
            }
        } else {
            pnext = pnext.wrapping_add_signed(incr);
            stack[size - 1] = pnext;
        }
    }
    stack.truncate(size - 1);
    stack
}

/// `cv2.convexHull(points, clockwise=clockwise)` (returned points, OpenCV's vertex
/// order and starting point).
pub fn convex_hull(points: &[IPoint], clockwise: bool) -> Vec<IPoint> {
    let total = points.len();
    if total == 0 {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..total).collect();
    order.sort_by(|&a, &b| {
        let (pa, pb) = (points[a], points[b]);
        pa.0.cmp(&pb.0).then(pa.1.cmp(&pb.1)).then(a.cmp(&b))
    });
    let (mut miny, mut maxy) = (0usize, 0usize);
    for i in 1..total {
        let y = points[order[i]].1;
        if points[order[miny]].1 > y {
            miny = i;
        }
        if points[order[maxy]].1 < y {
            maxy = i;
        }
    }
    let mut hull: Vec<usize> = Vec::new();
    if points[order[0]] == points[order[total - 1]] {
        hull.push(order[0]);
    } else {
        let mut tl = sklansky(points, &order, 0, maxy, -1, 1);
        let mut tr = sklansky(points, &order, total - 1, maxy, -1, -1);
        if !clockwise {
            std::mem::swap(&mut tl, &mut tr);
        }
        for &i in &tl[..tl.len() - 1] {
            hull.push(order[i]);
        }
        for i in (1..tr.len()).rev() {
            hull.push(order[tr[i]]);
        }
        let stop_idx: Option<usize> = if tr.len() > 2 {
            Some(tr[1])
        } else if tl.len() > 2 {
            Some(tl[tl.len() - 2])
        } else {
            None
        };

        let mut bl = sklansky(points, &order, 0, miny, 1, -1);
        let mut br = sklansky(points, &order, total - 1, miny, 1, 1);
        if clockwise {
            std::mem::swap(&mut bl, &mut br);
        }
        let (mut bl_count, mut br_count) = (bl.len(), br.len());
        if let Some(stop) = stop_idx {
            let check_idx: Option<usize> = if bl_count > 2 {
                Some(bl[1])
            } else if bl_count + br_count > 2 {
                Some(br[2 - bl_count])
            } else {
                None
            };
            if let Some(check) = check_idx {
                if check == stop || points[order[check]] == points[order[stop]] {
                    bl_count = bl_count.min(2);
                    br_count = br_count.min(2);
                }
            }
        }
        for &i in &bl[..bl_count - 1] {
            hull.push(order[i]);
        }
        for i in (1..br_count).rev() {
            hull.push(order[br[i]]);
        }
        rotate_to_monotonic(&mut hull);
    }
    hull.into_iter().map(|i| points[i]).collect()
}

/// OpenCV's final step of `convexHull`: a cyclic shift that makes the original
/// indices ascending or descending when possible.
fn rotate_to_monotonic(hull: &mut Vec<usize>) {
    let nout = hull.len();
    if nout < 3 {
        return;
    }
    let (mut min_idx, mut max_idx, mut lt) = (0usize, 0usize, 0usize);
    for i in 1..nout {
        let idx = hull[i];
        lt += usize::from(hull[i - 1] < idx);
        if lt > 1 && lt + 2 <= i {
            break;
        }
        if idx < hull[min_idx] {
            min_idx = i;
        }
        if idx > hull[max_idx] {
            max_idx = i;
        }
    }
    let mmdist = max_idx.abs_diff(min_idx);
    if (mmdist == 1 || mmdist == nout - 1) && (lt <= 1 || lt + 2 >= nout) {
        let ascending = (max_idx + 1) % nout == min_idx;
        let i0 = if ascending { min_idx } else { max_idx };
        if i0 > 0 {
            let mut out = Vec::with_capacity(nout);
            let mut j = i0;
            let mut complete = true;
            for i in 0..nout {
                let curr = hull[j];
                out.push(curr);
                let next_j = if j + 1 < nout { j + 1 } else { 0 };
                let next = hull[next_j];
                if i < nout - 1 && (ascending != (curr < next)) {
                    complete = false;
                    break;
                }
                j = next_j;
            }
            if complete {
                *hull = out;
            }
        }
    }
}

/// A rotated rectangle as `cv2.minAreaRect` returns it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotatedRect {
    /// Centre `(x, y)`.
    pub center: FPoint,
    /// `(width, height)`.
    pub size: FPoint,
    /// Angle in degrees.
    pub angle: f32,
}

/// `rotatingCalipers(..., CALIPERS_MINAREARECT)` of OpenCV; returns the corner and
/// the two side vectors.
fn rotating_calipers(points: &[FPoint]) -> [FPoint; 3] {
    let n = points.len();
    let mut minarea = f32::MAX;
    let mut vect = vec![(0f32, 0f32); n];
    let mut inv_len = vec![0f32; n];
    let (mut left, mut bottom, mut right, mut top) = (0usize, 0usize, 0usize, 0usize);
    let mut pt0 = points[0];
    let (mut left_x, mut right_x, mut top_y, mut bottom_y) = (pt0.0, pt0.0, pt0.1, pt0.1);
    for i in 0..n {
        if pt0.0 < left_x {
            left_x = pt0.0;
            left = i;
        }
        if pt0.0 > right_x {
            right_x = pt0.0;
            right = i;
        }
        if pt0.1 > top_y {
            top_y = pt0.1;
            top = i;
        }
        if pt0.1 < bottom_y {
            bottom_y = pt0.1;
            bottom = i;
        }
        let pt = points[if i + 1 < n { i + 1 } else { 0 }];
        let dx = f64::from(pt.0 - pt0.0);
        let dy = f64::from(pt.1 - pt0.1);
        vect[i] = (dx as f32, dy as f32);
        inv_len[i] = (1.0 / (dx * dx + dy * dy).sqrt()) as f32;
        pt0 = pt;
    }
    let mut orientation = 0f32;
    {
        let mut ax = f64::from(vect[n - 1].0);
        let mut ay = f64::from(vect[n - 1].1);
        for v in &vect {
            let bx = f64::from(v.0);
            let by = f64::from(v.1);
            let convexity = ax * by - ay * bx;
            if convexity != 0.0 {
                orientation = if convexity > 0.0 { 1.0 } else { -1.0 };
                break;
            }
            ax = bx;
            ay = by;
        }
    }
    let mut base_a = orientation;
    let mut base_b = 0f32;
    let mut seq = [bottom, right, top, left];
    // buffer: leftist point, base_a, width, base_b, height, bottom point, area
    let mut best: (usize, f32, f32, f32, f32, usize) = (0, 0.0, 0.0, 0.0, 0.0, 0);
    for _ in 0..n {
        let dp = [
            base_a * vect[seq[0]].0 + base_b * vect[seq[0]].1,
            -base_b * vect[seq[1]].0 + base_a * vect[seq[1]].1,
            -base_a * vect[seq[2]].0 - base_b * vect[seq[2]].1,
            base_b * vect[seq[3]].0 - base_a * vect[seq[3]].1,
        ];
        let mut main = 0usize;
        let mut maxcos = dp[0] * inv_len[seq[0]];
        for i in 1..4 {
            let cosalpha = dp[i] * inv_len[seq[i]];
            if cosalpha > maxcos {
                main = i;
                maxcos = cosalpha;
            }
        }
        let pindex = seq[main];
        let lead_x = vect[pindex].0 * inv_len[pindex];
        let lead_y = vect[pindex].1 * inv_len[pindex];
        match main {
            0 => {
                base_a = lead_x;
                base_b = lead_y;
            }
            1 => {
                base_a = lead_y;
                base_b = -lead_x;
            }
            2 => {
                base_a = -lead_x;
                base_b = -lead_y;
            }
            _ => {
                base_a = -lead_y;
                base_b = lead_x;
            }
        }
        seq[main] += 1;
        if seq[main] == n {
            seq[main] = 0;
        }
        let dx = points[seq[1]].0 - points[seq[3]].0;
        let dy = points[seq[1]].1 - points[seq[3]].1;
        let width = dx * base_a + dy * base_b;
        let dx = points[seq[2]].0 - points[seq[0]].0;
        let dy = points[seq[2]].1 - points[seq[0]].1;
        let height = -dx * base_b + dy * base_a;
        let area = width * height;
        if area <= minarea {
            minarea = area;
            best = (seq[3], base_a, width, base_b, height, seq[0]);
        }
    }
    let (li, a1, width, b1, height, bi) = best;
    let a2 = -b1;
    let b2 = a1;
    let c1 = a1 * points[li].0 + points[li].1 * b1;
    let c2 = a2 * points[bi].0 + points[bi].1 * b2;
    let idet = 1.0f32 / (a1 * b2 - a2 * b1);
    let px = (c1 * b2 - c2 * b1) * idet;
    let py = (a1 * c2 - a2 * c1) * idet;
    [
        (px, py),
        (a1 * width, b1 * width),
        (a2 * height, b2 * height),
    ]
}

/// `cv2.minAreaRect(points)` for integer points (a contour).
pub fn min_area_rect(points: &[IPoint]) -> RotatedRect {
    let hull: Vec<FPoint> = convex_hull(points, true)
        .into_iter()
        .map(|(x, y)| (x as f32, y as f32))
        .collect();
    let n = hull.len();
    let mut rect = RotatedRect {
        center: (0.0, 0.0),
        size: (0.0, 0.0),
        angle: 0.0,
    };
    if n > 2 {
        let out = rotating_calipers(&hull);
        rect.center = (
            out[0].0 + (out[1].0 + out[2].0) * 0.5,
            out[0].1 + (out[1].1 + out[2].1) * 0.5,
        );
        let (o1x, o1y) = (f64::from(out[1].0), f64::from(out[1].1));
        let (o2x, o2y) = (f64::from(out[2].0), f64::from(out[2].1));
        rect.size = (
            (o1x * o1x + o1y * o1y).sqrt() as f32,
            (o2x * o2x + o2y * o2y).sqrt() as f32,
        );
        rect.angle = o1y.atan2(o1x) as f32;
    } else if n == 2 {
        rect.center = ((hull[0].0 + hull[1].0) * 0.5, (hull[0].1 + hull[1].1) * 0.5);
        let dx = f64::from(hull[1].0 - hull[0].0);
        let dy = f64::from(hull[1].1 - hull[0].1);
        rect.size = ((dx * dx + dy * dy).sqrt() as f32, 0.0);
        rect.angle = dy.atan2(dx) as f32;
    } else if n == 1 {
        rect.center = hull[0];
    }
    rect.angle = (f64::from(rect.angle) * 180.0 / std::f64::consts::PI) as f32;
    // OpenCV 5 reports angles in [-90, 0): turn by 90 degrees (swapping the sides)
    // until the angle is in range (a point or segment at 0 degrees becomes -90).
    while rect.angle >= 0.0 {
        rect.angle -= 90.0;
        rect.size = (rect.size.1, rect.size.0);
    }
    while rect.angle < -90.0 {
        rect.angle += 90.0;
        rect.size = (rect.size.1, rect.size.0);
    }
    rect
}

/// `cv2.boxPoints(rect)`: the four corners.
pub fn box_points(rect: &RotatedRect) -> [FPoint; 4] {
    let angle = f64::from(rect.angle) * std::f64::consts::PI / 180.0;
    let b = angle.cos() as f32 * 0.5;
    let a = angle.sin() as f32 * 0.5;
    let (cx, cy) = rect.center;
    let (w, h) = rect.size;
    let p0 = (cx - a * h - b * w, cy + b * h - a * w);
    let p1 = (cx + a * h - b * w, cy - b * h - a * w);
    let p2 = (2.0 * cx - p0.0, 2.0 * cy - p0.1);
    let p3 = (2.0 * cx - p1.0, 2.0 * cy - p1.1);
    [p0, p1, p2, p3]
}

// ---------------------------------------------------------------------------------
// fillPoly (one polygon, colour 1) for the box score
// ---------------------------------------------------------------------------------

const XY_SHIFT: u32 = 16;
const XY_ONE: i64 = 1 << XY_SHIFT;
const NIL: usize = usize::MAX;

fn clip_line(width: i64, height: i64, p1: &mut (i64, i64), p2: &mut (i64, i64)) -> bool {
    let (right, bottom) = (width - 1, height - 1);
    if width <= 0 || height <= 0 {
        return false;
    }
    let code = |p: (i64, i64)| {
        i32::from(p.0 < 0)
            + i32::from(p.0 > right) * 2
            + i32::from(p.1 < 0) * 4
            + i32::from(p.1 > bottom) * 8
    };
    let (mut c1, mut c2) = (code(*p1), code(*p2));
    if (c1 & c2) == 0 && (c1 | c2) != 0 {
        if c1 & 12 != 0 {
            let a = if c1 < 8 { 0 } else { bottom };
            p1.0 += ((a - p1.1) as f64 * (p2.0 - p1.0) as f64 / (p2.1 - p1.1) as f64) as i64;
            p1.1 = a;
            c1 = i32::from(p1.0 < 0) + i32::from(p1.0 > right) * 2;
        }
        if c2 & 12 != 0 {
            let a = if c2 < 8 { 0 } else { bottom };
            p2.0 += ((a - p2.1) as f64 * (p2.0 - p1.0) as f64 / (p2.1 - p1.1) as f64) as i64;
            p2.1 = a;
            c2 = i32::from(p2.0 < 0) + i32::from(p2.0 > right) * 2;
        }
        if (c1 & c2) == 0 && (c1 | c2) != 0 {
            if c1 != 0 {
                let a = if c1 == 1 { 0 } else { right };
                p1.1 += ((a - p1.0) as f64 * (p2.1 - p1.1) as f64 / (p2.0 - p1.0) as f64) as i64;
                p1.0 = a;
                c1 = 0;
            }
            if c2 != 0 {
                let a = if c2 == 1 { 0 } else { right };
                p2.1 += ((a - p2.0) as f64 * (p2.1 - p1.1) as f64 / (p2.0 - p1.0) as f64) as i64;
                p2.0 = a;
                c2 = 0;
            }
        }
    }
    (c1 | c2) == 0
}

fn draw_line(mask: &mut [u8], width: usize, height: usize, p1: IPoint, p2: IPoint) {
    let (w, h) = (width as i64, height as i64);
    let mut a = (i64::from(p1.0), i64::from(p1.1));
    let mut b = (i64::from(p2.0), i64::from(p2.1));
    let outside = |p: (i64, i64)| p.0 < 0 || p.0 >= w || p.1 < 0 || p.1 >= h;
    if (outside(a) || outside(b)) && !clip_line(w, h, &mut a, &mut b) {
        return;
    }
    let (mut x, mut y) = a;
    let (mut dx, mut dy) = (b.0 - a.0, b.1 - a.1);
    let (mut delta_x, mut delta_y) = (1i64, 1i64);
    if dx < 0 {
        dx = -dx;
        dy = -dy;
        (x, y) = b;
    }
    if dy < 0 {
        dy = -dy;
        delta_y = -1;
    }
    let vert = dy > dx;
    if vert {
        std::mem::swap(&mut dx, &mut dy);
        std::mem::swap(&mut delta_x, &mut delta_y);
    }
    let mut err = dx - (dy + dy);
    let plus_delta = dx + dx;
    let minus_delta = -(dy + dy);
    let (mut minus_shift, mut plus_shift, mut minus_step, mut plus_step) = (delta_x, 0, 0, delta_y);
    if vert {
        std::mem::swap(&mut plus_step, &mut plus_shift);
        std::mem::swap(&mut minus_step, &mut minus_shift);
    }
    for _ in 0..=dx {
        if x >= 0 && y >= 0 && x < w && y < h {
            mask[y as usize * width + x as usize] = 1;
        }
        let neg = err < 0;
        err += minus_delta + if neg { plus_delta } else { 0 };
        x += minus_shift + if neg { plus_shift } else { 0 };
        y += minus_step + if neg { plus_step } else { 0 };
    }
}

#[derive(Clone, Copy)]
struct PolyEdge {
    y0: i64,
    y1: i64,
    x: i64,
    dx: i64,
    next: usize,
}

pub fn fill_poly(mask: &mut [u8], width: usize, height: usize, polygon: &[IPoint]) {
    let n = polygon.len();
    if n == 0 {
        return;
    }
    let (w, h) = (width as i64, height as i64);
    let out = |p: (i64, i64)| p.0 < 0 || p.0 >= w || p.1 < 0 || p.1 >= h;
    let fixed = |p: IPoint| (i64::from(p.0) << XY_SHIFT, i64::from(p.1));
    let mut edges: Vec<PolyEdge> = Vec::with_capacity(n + 2);
    let mut pt0 = fixed(polygon[n - 1]);
    for &v in polygon {
        let pt1 = fixed(v);
        let mut t0 = ((pt0.0 + (XY_ONE >> 1)) >> XY_SHIFT, pt0.1);
        let mut t1 = ((pt1.0 + (XY_ONE >> 1)) >> XY_SHIFT, pt1.1);
        draw_line(
            mask,
            width,
            height,
            (t0.0 as i32, t0.1 as i32),
            (t1.0 as i32, t1.1 as i32),
        );
        let (mut c0, mut c1) = (pt0, pt1);
        if out(t0) || out(t1) {
            clip_line(w, h, &mut t0, &mut t1);
            if t0.1 != t1.1 {
                c0.1 = t0.1;
                c1.1 = t1.1;
            }
        }
        c0.0 = t0.0 << XY_SHIFT;
        c1.0 = t1.0 << XY_SHIFT;
        if pt0.1 != pt1.1 {
            let dx = (c1.0 - c0.0) / (c1.1 - c0.1);
            edges.push(if pt0.1 < pt1.1 {
                PolyEdge {
                    y0: pt0.1,
                    y1: pt1.1,
                    x: c0.0 + (pt0.1 - c0.1) * dx,
                    dx,
                    next: NIL,
                }
            } else {
                PolyEdge {
                    y0: pt1.1,
                    y1: pt0.1,
                    x: c1.0 + (pt1.1 - c1.1) * dx,
                    dx,
                    next: NIL,
                }
            });
        }
        pt0 = pt1;
    }
    fill_edge_collection(mask, width, height, edges);
}

fn fill_edge_collection(mask: &mut [u8], width: usize, height: usize, mut edges: Vec<PolyEdge>) {
    let total = edges.len();
    if total < 2 {
        return;
    }
    let delta = XY_ONE - 1;
    let (mut y_min, mut y_max) = (i64::MAX, i64::MIN);
    let (mut x_min, mut x_max) = (i64::MAX, -1i64);
    for e in &edges {
        let x1 = e.x + (e.y1 - e.y0) * e.dx;
        y_min = y_min.min(e.y0);
        y_max = y_max.max(e.y1);
        x_min = x_min.min(e.x).min(x1);
        x_max = x_max.max(e.x).max(x1);
    }
    if y_max < 0 || y_min >= height as i64 || x_max < 0 || x_min >= (width as i64) << XY_SHIFT {
        return;
    }
    edges.sort_by(|a, b| a.y0.cmp(&b.y0).then(a.x.cmp(&b.x)).then(a.dx.cmp(&b.dx)));
    let sentinel = PolyEdge {
        y0: i64::from(i32::MAX),
        y1: 0,
        x: 0,
        dx: 0,
        next: NIL,
    };
    edges.push(sentinel);
    let tmp = edges.len();
    edges.push(sentinel);
    let mut i = 0usize;
    let y_max = y_max.min(height as i64);
    let mut y = edges[0].y0;
    while y < y_max {
        let mut draw = false;
        let clipline = y < 0;
        let mut prelast = tmp;
        let mut last = edges[tmp].next;
        while last != NIL || edges[i].y0 == y {
            if last != NIL && edges[last].y1 == y {
                edges[prelast].next = edges[last].next;
                last = edges[last].next;
                continue;
            }
            let keep_prelast = prelast;
            if last != NIL && (edges[i].y0 > y || edges[last].x < edges[i].x) {
                prelast = last;
                last = edges[last].next;
            } else if i < total {
                edges[prelast].next = i;
                edges[i].next = last;
                prelast = i;
                i += 1;
            } else {
                break;
            }
            if draw {
                if !clipline {
                    let (kx, px) = (edges[keep_prelast].x, edges[prelast].x);
                    let (mut x1, mut x2) = if kx > px {
                        ((px + delta) >> XY_SHIFT, kx >> XY_SHIFT)
                    } else {
                        ((kx + delta) >> XY_SHIFT, px >> XY_SHIFT)
                    };
                    if x1 < width as i64 && x2 >= 0 {
                        x1 = x1.max(0);
                        x2 = x2.min(width as i64 - 1);
                        for x in x1..=x2 {
                            mask[y as usize * width + x as usize] = 1;
                        }
                    }
                }
                let d = edges[keep_prelast].dx;
                edges[keep_prelast].x += d;
                let d = edges[prelast].dx;
                edges[prelast].x += d;
            }
            draw = !draw;
        }
        let mut keep_prelast = NIL;
        loop {
            let mut prelast = tmp;
            let mut last = edges[tmp].next;
            let mut last_exchange = NIL;
            while last != keep_prelast && last != NIL && edges[last].next != NIL {
                let te = edges[last].next;
                if edges[last].x > edges[te].x {
                    edges[prelast].next = te;
                    edges[last].next = edges[te].next;
                    edges[te].next = last;
                    prelast = te;
                    last_exchange = prelast;
                } else {
                    prelast = last;
                    last = te;
                }
            }
            if last_exchange == NIL {
                break;
            }
            keep_prelast = last_exchange;
            if keep_prelast == edges[tmp].next || keep_prelast == tmp {
                break;
            }
        }
        y += 1;
    }
}

// ---------------------------------------------------------------------------------
// unclip: shapely area/length + pyclipper (Clipper 6.4.2) round offset
// ---------------------------------------------------------------------------------

/// Signed area of a closed ring as GEOS `Area::ofRingSigned` (shapely).
fn geos_ring_area(ring: &[(f64, f64)]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    let mut p1 = ring[0];
    let mut p2 = ring[1];
    let x0 = p1.0;
    p2.0 -= x0;
    for i in 1..n - 1 {
        let p0y = p1.1;
        p1 = p2;
        p2 = ring[i + 1];
        p2.0 -= x0;
        sum += p1.0 * (p0y - p2.1);
    }
    sum / 2.0
}

/// Length of a line as GEOS `Length::ofLine`.
fn geos_length(line: &[(f64, f64)]) -> f64 {
    let mut len = 0.0;
    for w in line.windows(2) {
        let dx = w[1].0 - w[0].0;
        let dy = w[1].1 - w[0].1;
        len += (dx * dx + dy * dy).sqrt();
    }
    len
}

/// The unclip distance of rapidocr: `Polygon(box).area * ratio / Polygon(box).length`.
pub fn unclip_distance(points: &[FPoint], ratio: f64) -> f64 {
    let mut ring: Vec<(f64, f64)> = points
        .iter()
        .map(|&(x, y)| (f64::from(x), f64::from(y)))
        .collect();
    ring.push(ring[0]);
    geos_ring_area(&ring).abs() * ratio / geos_length(&ring)
}

/// Clipper's `Round` (half away from zero) to an integer coordinate.
fn clipper_round(v: f64) -> i64 {
    if v < 0.0 {
        (v - 0.5) as i64
    } else {
        (v + 0.5) as i64
    }
}

fn clipper_area(poly: &[(i64, i64)]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut a = 0.0;
    let mut j = n - 1;
    for i in 0..n {
        a += (poly[j].0 as f64 + poly[i].0 as f64) * (poly[j].1 as f64 - poly[i].1 as f64);
        j = i;
    }
    -a * 0.5
}

fn unit_normal(p1: (i64, i64), p2: (i64, i64)) -> (f64, f64) {
    if p1 == p2 {
        return (0.0, 0.0);
    }
    let mut dx = (p2.0 - p1.0) as f64;
    let mut dy = (p2.1 - p1.1) as f64;
    let f = 1.0 / (dx * dx + dy * dy).sqrt();
    dx *= f;
    dy *= f;
    (dy, -dx)
}

/// `pyclipper.PyclipperOffset` with `JT_ROUND`, `ET_CLOSEDPOLYGON`, default arc
/// tolerance 0.25, on one closed path whose float coordinates pyclipper truncates to
/// integers; `Execute(delta)` for `delta > 0`.
///
/// The union pass Clipper runs on the result is not reproduced: for the convex
/// polygons offset here it only drops duplicate and collinear vertices, which do not
/// change the convex hull that `minAreaRect` uses next.
pub fn offset_round(path: &[FPoint], delta: f64) -> Vec<IPoint> {
    let src: Vec<(i64, i64)> = path.iter().map(|&(x, y)| (x as i64, y as i64)).collect();
    // AddPath: strip duplicates (closing ones first) and find the lowest point.
    let mut high = src.len() as isize - 1;
    if high < 0 {
        return Vec::new();
    }
    while high > 0 && src[0] == src[high as usize] {
        high -= 1;
    }
    let mut contour = vec![src[0]];
    // (Clipper also records the lowest point; with one path it only matters for
    // the orientation fix below, which uses the signed area directly.)
    let mut j = 0usize;
    for &p in &src[1..=high as usize] {
        if contour[j] != p {
            j += 1;
            contour.push(p);
        }
    }
    if j < 2 {
        return Vec::new();
    }
    // FixOrientations: the (only) path must have a positive area.
    if clipper_area(&contour) < 0.0 {
        contour.reverse();
    }
    // DoOffset
    const ARC_TOLERANCE: f64 = 0.25;
    let y = if ARC_TOLERANCE > delta.abs() * ARC_TOLERANCE {
        delta.abs() * ARC_TOLERANCE
    } else {
        ARC_TOLERANCE
    };
    let pi = std::f64::consts::PI;
    let two_pi = pi * 2.0;
    let mut steps = pi / (1.0 - y / delta.abs()).acos();
    if steps > delta.abs() * pi {
        steps = delta.abs() * pi;
    }
    let sin = (two_pi / steps).sin();
    let cos = (two_pi / steps).cos();
    let steps_per_rad = steps / two_pi;

    let len = contour.len();
    let mut normals = Vec::with_capacity(len);
    for j in 0..len - 1 {
        normals.push(unit_normal(contour[j], contour[j + 1]));
    }
    normals.push(unit_normal(contour[len - 1], contour[0]));

    let mut dest: Vec<(i64, i64)> = Vec::new();
    let off = |p: (i64, i64), n: (f64, f64)| {
        (
            clipper_round(p.0 as f64 + n.0 * delta),
            clipper_round(p.1 as f64 + n.1 * delta),
        )
    };
    let mut k = len - 1;
    for j in 0..len {
        let (nk, nj) = (normals[k], normals[j]);
        let mut sin_a = nk.0 * nj.1 - nj.0 * nk.1;
        let mut done = false;
        if (sin_a * delta).abs() < 1.0 {
            let cos_a = nk.0 * nj.0 + nj.1 * nk.1;
            if cos_a > 0.0 {
                dest.push(off(contour[j], nk));
                done = true;
            }
        } else {
            sin_a = sin_a.clamp(-1.0, 1.0);
        }
        if !done {
            if sin_a * delta < 0.0 {
                dest.push(off(contour[j], nk));
                dest.push(contour[j]);
                dest.push(off(contour[j], nj));
            } else {
                // DoRound
                let a = sin_a.atan2(nk.0 * nj.0 + nk.1 * nj.1);
                let n_steps = (clipper_round(steps_per_rad * a.abs()) as i32).max(1);
                let (mut x, mut yv) = nk;
                for _ in 0..n_steps {
                    dest.push((
                        clipper_round(contour[j].0 as f64 + x * delta),
                        clipper_round(contour[j].1 as f64 + yv * delta),
                    ));
                    let x2 = x;
                    x = x * cos - sin * yv;
                    yv = x2 * sin + yv * cos;
                }
                dest.push(off(contour[j], nj));
            }
        }
        k = j;
    }
    dest.into_iter()
        .map(|(x, y)| (x as i32, y as i32))
        .collect()
}

// ---------------------------------------------------------------------------------
// getPerspectiveTransform, warpPerspective (INTER_CUBIC, BORDER_REPLICATE)
// ---------------------------------------------------------------------------------

/// `cv2.getPerspectiveTransform(src, dst)` (DECOMP_LU) as a row-major 3x3 matrix.
pub fn perspective_transform(src: &[FPoint; 4], dst: &[FPoint; 4]) -> Option<[f64; 9]> {
    let mut a = [[0f64; 8]; 8];
    let mut b = [0f64; 8];
    for i in 0..4 {
        a[i][0] = f64::from(src[i].0);
        a[i + 4][3] = f64::from(src[i].0);
        a[i][1] = f64::from(src[i].1);
        a[i + 4][4] = f64::from(src[i].1);
        a[i][2] = 1.0;
        a[i + 4][5] = 1.0;
        a[i][6] = f64::from(-src[i].0 * dst[i].0);
        a[i][7] = f64::from(-src[i].1 * dst[i].0);
        a[i + 4][6] = f64::from(-src[i].0 * dst[i].1);
        a[i + 4][7] = f64::from(-src[i].1 * dst[i].1);
        b[i] = f64::from(dst[i].0);
        b[i + 4] = f64::from(dst[i].1);
    }
    lu_solve(&mut a, &mut b)?;
    Some([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], 1.0])
}

/// OpenCV `LUImpl` (Gaussian elimination with partial pivoting), solving in place.
fn lu_solve(a: &mut [[f64; 8]; 8], b: &mut [f64; 8]) -> Option<()> {
    let m = 8;
    let eps = f64::EPSILON * 100.0;
    for i in 0..m {
        let mut k = i;
        for j in i + 1..m {
            if a[j][i].abs() > a[k][i].abs() {
                k = j;
            }
        }
        if a[k][i].abs() < eps {
            return None;
        }
        if k != i {
            a.swap(i, k);
            b.swap(i, k);
        }
        let d = -1.0 / a[i][i];
        for j in i + 1..m {
            let alpha = a[j][i] * d;
            for c in i + 1..m {
                a[j][c] += alpha * a[i][c];
            }
            b[j] += alpha * b[i];
        }
    }
    for i in (0..m).rev() {
        let mut s = b[i];
        for c in i + 1..m {
            s -= a[i][c] * b[c];
        }
        b[i] = s / a[i][i];
    }
    Some(())
}

/// `cv::invert` of a 3x3 matrix (DECOMP_LU closed form).
fn invert3(m: &[f64; 9]) -> [f64; 9] {
    let s = |r: usize, c: usize| m[r * 3 + c];
    let det = s(0, 0) * (s(1, 1) * s(2, 2) - s(1, 2) * s(2, 1))
        - s(0, 1) * (s(1, 0) * s(2, 2) - s(1, 2) * s(2, 0))
        + s(0, 2) * (s(1, 0) * s(2, 1) - s(1, 1) * s(2, 0));
    if det == 0.0 {
        return [0.0; 9];
    }
    let d = 1.0 / det;
    [
        (s(1, 1) * s(2, 2) - s(1, 2) * s(2, 1)) * d,
        (s(0, 2) * s(2, 1) - s(0, 1) * s(2, 2)) * d,
        (s(0, 1) * s(1, 2) - s(0, 2) * s(1, 1)) * d,
        (s(1, 2) * s(2, 0) - s(1, 0) * s(2, 2)) * d,
        (s(0, 0) * s(2, 2) - s(0, 2) * s(2, 0)) * d,
        (s(0, 2) * s(1, 0) - s(0, 0) * s(1, 2)) * d,
        (s(1, 0) * s(2, 1) - s(1, 1) * s(2, 0)) * d,
        (s(0, 1) * s(2, 0) - s(0, 0) * s(2, 1)) * d,
        (s(0, 0) * s(1, 1) - s(0, 1) * s(1, 0)) * d,
    ]
}

/// Bicubic weights of OpenCV (`A = -0.75`) for the fraction `x`, in `f32`.
fn cubic_coeffs(x: f32) -> [f32; 4] {
    const A: f32 = -0.75;
    let c0 = ((A * (x + 1.0) - 5.0 * A) * (x + 1.0) + 8.0 * A) * (x + 1.0) - 4.0 * A;
    let c1 = ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0;
    let c2 = ((A + 2.0) * (1.0 - x) - (A + 3.0)) * (1.0 - x) * (1.0 - x) + 1.0;
    let c3 = 1.0 - c0 - c1 - c2;
    [c0, c1, c2, c3]
}

/// `cv2.warpPerspective(image, M, (width, height), flags=cv2.INTER_CUBIC,
/// borderMode=cv2.BORDER_REPLICATE)` where `M` maps source to destination.
///
/// OpenCV 5 samples at continuous coordinates (no 1/32 fixed-point table): the
/// source position is computed in `f64`, its fraction narrowed to `f32`, and the
/// 4x4 bicubic sum is taken in `f32` (rows first) and rounded half to even.
pub fn warp_perspective_cubic(image: &Image, m: &[f64; 9], width: u32, height: u32) -> Image {
    let inv = invert3(m);
    let (dw, dh) = (width as usize, height as usize);
    let (sw, sh) = (i64::from(image.width), i64::from(image.height));
    let stride = image.width as usize * 3;
    let mut data = vec![0u8; dw * dh * 3];
    for y in 0..dh {
        let yf = y as f64;
        for x in 0..dw {
            let xf = x as f64;
            let w = inv[6] * xf + inv[7] * yf + inv[8];
            let w = if w != 0.0 { 1.0 / w } else { 0.0 };
            let sx = (inv[0] * xf + inv[1] * yf + inv[2]) * w;
            let sy = (inv[3] * xf + inv[4] * yf + inv[5]) * w;
            let (ix, iy) = (sx.floor(), sy.floor());
            let cx = cubic_coeffs((sx - ix) as f32);
            let cy = cubic_coeffs((sy - iy) as f32);
            let (ix, iy) = (ix as i64, iy as i64);
            let xs: [usize; 4] =
                std::array::from_fn(|i| (ix - 1 + i as i64).clamp(0, sw - 1) as usize);
            let ys: [usize; 4] =
                std::array::from_fn(|i| (iy - 1 + i as i64).clamp(0, sh - 1) as usize);
            let out = (y * dw + x) * 3;
            for c in 0..3 {
                let mut v = 0f32;
                for (r, &yr) in ys.iter().enumerate() {
                    let row = &image.data[yr * stride..];
                    let mut h = 0f32;
                    for (q, &xq) in xs.iter().enumerate() {
                        h += f32::from(row[xq * 3 + c]) * cx[q];
                    }
                    v += h * cy[r];
                }
                data[out + c] = v.round_ties_even().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Image {
        width,
        height,
        data,
    }
}

// ---------------------------------------------------------------------------------
// rapidocr helpers built on the above
// ---------------------------------------------------------------------------------

/// `get_mini_boxes`: corners of the min-area rectangle ordered as rapidocr does,
/// and its shorter side.
pub fn mini_box(points: &[IPoint]) -> ([FPoint; 4], f32) {
    let rect = min_area_rect(points);
    let mut pts = box_points(&rect).to_vec();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0)); // Python `sorted` is stable
    let (i1, i4) = if pts[1].1 > pts[0].1 { (0, 1) } else { (1, 0) };
    let (i2, i3) = if pts[3].1 > pts[2].1 { (2, 3) } else { (3, 2) };
    (
        [pts[i1], pts[i2], pts[i3], pts[i4]],
        rect.size.0.min(rect.size.1),
    )
}

/// `np.linalg.norm` of the float32 difference `a - b`.
pub fn norm32(a: FPoint, b: FPoint) -> f32 {
    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
    (dx * dx + dy * dy).sqrt()
}

/// `get_rotate_crop_image`: the perspective crop of one box (bicubic, replicated
/// border), turned 90 degrees counter-clockwise when it is tall.
pub fn rotate_crop_image(image: &Image, quad: &[FPoint; 4]) -> Option<Image> {
    let w = norm32(quad[0], quad[1]).max(norm32(quad[2], quad[3])) as u32;
    let h = norm32(quad[0], quad[3]).max(norm32(quad[1], quad[2])) as u32;
    if w == 0 || h == 0 {
        return None;
    }
    let (wf, hf) = (w as f32, h as f32);
    let dst = [(0.0, 0.0), (wf, 0.0), (wf, hf), (0.0, hf)];
    let m = perspective_transform(quad, &dst)?;
    let crop = warp_perspective_cubic(image, &m, w, h);
    if f64::from(h) / f64::from(w) >= 1.5 {
        Some(rot90(&crop))
    } else {
        Some(crop)
    }
}

/// `np.rot90`: 90 degrees counter-clockwise.
fn rot90(image: &Image) -> Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut data = Vec::with_capacity(w * h * 3);
    for x in (0..w).rev() {
        for y in 0..h {
            let i = (y * w + x) * 3;
            data.extend_from_slice(&image.data[i..i + 3]);
        }
    }
    Image {
        width: image.height,
        height: image.width,
        data,
    }
}

pub fn box_score_fast(pred: &[f32], w: usize, h: usize, quad: &[FPoint; 4]) -> f64 {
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
    fill_poly(&mut mask, mw, mh, &poly);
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
        sum * (1.0 / count as f64)
    }
}
