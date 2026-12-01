//! Template matching: a pure-Rust port of the Python bot's `TemplateMatcher`
//! (`cv2.matchTemplate` with `TM_CCOEFF_NORMED`).
//!
//! The score of a window is OpenCV's
//! `sum((I - mean(I)) * (T - mean(T))) / sqrt(sum((I - mean(I))^2) * sum((T - mean(T))^2))`
//! with per-channel means and sums over the channels. The cross-correlation
//! numerator comes from an overlap-save 2-D FFT correlation in f64 (`rustfft`,
//! tiles spread over a few threads), or from a direct sum when that is cheaper; the window statistics from exact integer box sums. The degenerate
//! cases follow OpenCV's `common_matchTemplate`: a template without variance gives
//! 1 everywhere, a window without variance gives 0.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use tb_core::{BoxRegion, Confidence, Point, Result, TbError};

use crate::image::Image;

/// Which match to return when several windows pass the threshold (the Python
/// `MatchMode`). The corner modes compare the top-left corners of the windows:
/// `TopLeft` is the smallest `(y, x)`, `LeftTop` the smallest `(x, y)`, and so on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchMode {
    /// The highest score (first in row-major order on ties).
    Best,
    /// Topmost, then leftmost.
    TopLeft,
    /// Topmost, then rightmost.
    TopRight,
    /// Bottommost, then leftmost.
    BottomLeft,
    /// Bottommost, then rightmost.
    BottomRight,
    /// Leftmost, then topmost.
    LeftTop,
    /// Leftmost, then bottommost.
    LeftBottom,
    /// Rightmost, then topmost.
    RightTop,
    /// Rightmost, then bottommost.
    RightBottom,
}

impl MatchMode {
    /// Sort key of a top-left corner; the selected match has the smallest key.
    fn key(self, x: i64, y: i64) -> (i64, i64) {
        match self {
            Self::Best | Self::TopLeft => (y, x),
            Self::TopRight => (y, -x),
            Self::BottomLeft => (-y, x),
            Self::BottomRight => (-y, -x),
            Self::LeftTop => (x, y),
            Self::LeftBottom => (x, -y),
            Self::RightTop => (-x, y),
            Self::RightBottom => (-x, -y),
        }
    }
}

/// A match: the template-sized region at the matched position and its score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchResult {
    /// Where the template matched (top-left corner and template size).
    pub region: BoxRegion,
    /// The `TM_CCOEFF_NORMED` score of that window.
    pub confidence: Confidence,
}

/// The `TM_CCOEFF_NORMED` score of every window position, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreMap {
    /// Number of window positions per row (`base width - template width + 1`).
    pub width: usize,
    /// Number of rows of positions (`base height - template height + 1`).
    pub height: usize,
    /// `width * height` scores; position (x, y) is at `y * width + x`.
    pub scores: Vec<f32>,
    template_width: i32,
    template_height: i32,
}

impl ScoreMap {
    fn result(&self, x: usize, y: usize) -> MatchResult {
        MatchResult {
            region: BoxRegion::new(
                Point::new(x as i32, y as i32),
                self.template_width,
                self.template_height,
            ),
            confidence: Confidence(self.scores[y * self.width + x]),
        }
    }
}

/// Finds `tpl` in `base` (the Python `TemplateMatcher.find_template_match`).
///
/// `Best` returns the highest-scoring window when its score is at least
/// `threshold`; the other modes pick, among all windows scoring at least
/// `threshold`, the one ordered first by the mode.
///
/// # Errors
///
/// [`TbError::TemplateTooLarge`] when the template exceeds the base in any
/// dimension, [`TbError::InvalidInput`] for an empty image.
pub fn find_template(
    base: &Image,
    tpl: &Image,
    mode: MatchMode,
    threshold: Confidence,
    grayscale: bool,
) -> Result<Option<MatchResult>> {
    let map = match_template(base, tpl, grayscale)?;
    if mode == MatchMode::Best {
        // cv2.minMaxLoc: the first maximum in row-major order.
        let mut best = 0;
        for (i, &s) in map.scores.iter().enumerate() {
            if s > map.scores[best] {
                best = i;
            }
        }
        let hit = map.result(best % map.width, best / map.width);
        return Ok((hit.confidence.0 >= threshold.0).then_some(hit));
    }
    let mut selected: Option<((i64, i64), usize)> = None;
    for (i, &s) in map.scores.iter().enumerate() {
        if s >= threshold.0 {
            let key = mode.key((i % map.width) as i64, (i / map.width) as i64);
            if selected.is_none_or(|(best, _)| key < best) {
                selected = Some((key, i));
            }
        }
    }
    Ok(selected.map(|(_, i)| map.result(i % map.width, i / map.width)))
}

/// Finds every match of `tpl` in `base` (the Python
/// `TemplateMatcher.find_all_template_matches`): all windows scoring at least
/// `threshold`, score-descending (row-major among equal scores), dropping any
/// window closer than `min_distance` px to an already kept one.
///
/// # Errors
///
/// As [`find_template`].
pub fn find_all(
    base: &Image,
    tpl: &Image,
    threshold: Confidence,
    grayscale: bool,
    min_distance: i32,
) -> Result<Vec<MatchResult>> {
    let map = match_template(base, tpl, grayscale)?;
    let mut candidates: Vec<usize> = (0..map.scores.len())
        .filter(|&i| map.scores[i] >= threshold.0)
        .collect();
    // Stable, like Python's `sort(reverse=True)`.
    candidates.sort_by(|&a, &b| map.scores[b].total_cmp(&map.scores[a]));
    let min_dist_sq = i64::from(min_distance) * i64::from(min_distance);
    let mut kept: Vec<(i64, i64)> = Vec::new();
    let mut out = Vec::new();
    for i in candidates {
        let (x, y) = ((i % map.width) as i64, (i / map.width) as i64);
        if kept
            .iter()
            .all(|&(kx, ky)| (x - kx) * (x - kx) + (y - ky) * (y - ky) >= min_dist_sq)
        {
            kept.push((x, y));
            out.push(map.result(i % map.width, i / map.width));
        }
    }
    Ok(out)
}

/// `cv2.matchTemplate(base, tpl, cv2.TM_CCOEFF_NORMED)` after the Python bot's
/// image preparation (size check, optional grayscale conversion).
///
/// # Errors
///
/// As [`find_template`].
pub fn match_template(base: &Image, tpl: &Image, grayscale: bool) -> Result<ScoreMap> {
    if tpl.width > base.width || tpl.height > base.height {
        return Err(TbError::TemplateTooLarge {
            base_width: base.width,
            base_height: base.height,
            template_width: tpl.width,
            template_height: tpl.height,
        });
    }
    if tpl.width == 0 || tpl.height == 0 {
        return Err(TbError::InvalidInput("empty template image".into()));
    }
    let (b, t) = if grayscale {
        (Planes::gray(base), Planes::gray(tpl))
    } else {
        (Planes::color(base), Planes::color(tpl))
    };
    Ok(ScoreMap {
        width: b.width - t.width + 1,
        height: b.height - t.height + 1,
        scores: ccoeff_normed(&b, &t),
        template_width: tpl.width as i32,
        template_height: tpl.height as i32,
    })
}

/// An interleaved 8-bit image with 1 or 3 channels.
struct Planes<'a> {
    width: usize,
    height: usize,
    channels: usize,
    data: std::borrow::Cow<'a, [u8]>,
}

impl<'a> Planes<'a> {
    fn color(img: &'a Image) -> Self {
        Self {
            width: img.width as usize,
            height: img.height as usize,
            channels: 3,
            data: std::borrow::Cow::Borrowed(&img.data),
        }
    }

    fn gray(img: &Image) -> Planes<'static> {
        Planes {
            width: img.width as usize,
            height: img.height as usize,
            channels: 1,
            data: std::borrow::Cow::Owned(img.to_gray()),
        }
    }

    fn at(&self, x: usize, y: usize, c: usize) -> u8 {
        self.data[(y * self.width + x) * self.channels + c]
    }
}

/// OpenCV's `matchTemplate` + `common_matchTemplate` for `TM_CCOEFF_NORMED`.
fn ccoeff_normed(base: &Planes, tpl: &Planes) -> Vec<f32> {
    let (rw, rh) = (base.width - tpl.width + 1, base.height - tpl.height + 1);
    let cn = base.channels;
    let inv_area = 1.0 / (tpl.width * tpl.height) as f64;

    // meanStdDev of the template (population variance), from exact integer sums.
    let mut tpl_mean = [0.0_f64; 3];
    let mut templ_norm = 0.0_f64;
    for (c, mean) in tpl_mean.iter_mut().enumerate().take(cn) {
        let (mut s, mut q) = (0_u64, 0_u64);
        for v in tpl.data.iter().skip(c).step_by(cn) {
            s += u64::from(*v);
            q += u64::from(*v) * u64::from(*v);
        }
        *mean = s as f64 * inv_area;
        templ_norm += (q as f64 * inv_area - *mean * *mean).max(0.0);
    }
    if templ_norm < f64::EPSILON {
        return vec![1.0; rw * rh];
    }
    let templ_norm = templ_norm.sqrt() / inv_area.sqrt();

    let numerator = if use_direct(base, tpl) {
        direct_numerator(base, tpl, &tpl_mean[..cn])
    } else {
        fft_numerator(base, tpl, &tpl_mean[..cn])
    };

    let mut scores = vec![0.0_f32; rw * rh];
    par_rows(&mut scores, rw, |y0, out| {
        let mut sums = WindowSums::new(base, tpl.width, tpl.height, y0);
        for (dy, row) in out.chunks_mut(rw).enumerate() {
            if dy > 0 {
                sums.advance();
            }
            let at = (y0 + dy) * rw;
            for (x, score) in row.iter_mut().enumerate() {
                let (mean2, sum2) = sums.at(x);
                *score = normed_score(numerator[at + x], mean2 * inv_area, sum2, templ_norm);
            }
        }
    });
    give_back(&F64_POOL, numerator);
    scores
}

/// The last step of OpenCV's `common_matchTemplate` for one window.
fn normed_score(num: f64, wnd_mean2: f64, wnd_sum2: f64, templ_norm: f64) -> f32 {
    let diff2 = (wnd_sum2 - wnd_mean2).max(0.0);
    let t = if diff2 <= 0.5_f64.min(10.0 * f64::from(f32::EPSILON) * wnd_sum2) {
        0.0 // OpenCV: "avoid rounding errors" (flat window)
    } else {
        diff2.sqrt() * templ_norm
    };
    let score = if num.abs() < t {
        num / t
    } else if num.abs() < t * 1.125 {
        if num > 0.0 {
            1.0
        } else {
            -1.0
        }
    } else {
        0.0
    };
    score as f32
}

/// Running window sums of one band of result rows, streamed row by row so the
/// state stays small: per channel, the window sum and the window sum of squares
/// (exact integers, as OpenCV's integral-image lookups).
struct WindowSums<'a> {
    base: &'a Planes<'a>,
    tw: usize,
    th: usize,
    rw: usize,
    /// First image row of the current windows.
    top: usize,
    acc_s: Vec<u64>,
    acc_q: Vec<u64>,
    row_s: Vec<u64>,
    row_q: Vec<u64>,
}

impl<'a> WindowSums<'a> {
    fn new(base: &'a Planes<'a>, tw: usize, th: usize, top: usize) -> Self {
        let rw = base.width - tw + 1;
        let len = rw * base.channels;
        let mut sums = Self {
            base,
            tw,
            th,
            rw,
            top,
            acc_s: vec![0; len],
            acc_q: vec![0; len],
            row_s: vec![0; len],
            row_q: vec![0; len],
        };
        for r in top..top + th {
            sums.load_row(r);
            sums.add_row(true);
        }
        sums
    }

    /// Horizontal window sums of image row `r` into `row_s` / `row_q`.
    fn load_row(&mut self, r: usize) {
        let (w, cn, tw, rw) = (self.base.width, self.base.channels, self.tw, self.rw);
        let line = &self.base.data[r * w * cn..(r + 1) * w * cn];
        for c in 0..cn {
            let px = |x: usize| u64::from(line[x * cn + c]);
            let (mut s, mut q) = (0_u64, 0_u64);
            for x in 0..tw {
                s += px(x);
                q += px(x) * px(x);
            }
            let (rs, rq) = (
                &mut self.row_s[c * rw..(c + 1) * rw],
                &mut self.row_q[c * rw..(c + 1) * rw],
            );
            rs[0] = s;
            rq[0] = q;
            for x in 1..rw {
                let (out, inn) = (px(x - 1), px(x + tw - 1));
                s = s + inn - out;
                q = q + inn * inn - out * out;
                rs[x] = s;
                rq[x] = q;
            }
        }
    }

    fn add_row(&mut self, add: bool) {
        let pairs = self.acc_s.iter_mut().zip(&self.row_s);
        let pairs_q = self.acc_q.iter_mut().zip(&self.row_q);
        if add {
            pairs.for_each(|(a, r)| *a += r);
            pairs_q.for_each(|(a, r)| *a += r);
        } else {
            pairs.for_each(|(a, r)| *a -= r);
            pairs_q.for_each(|(a, r)| *a -= r);
        }
    }

    /// Moves the windows one row down.
    fn advance(&mut self) {
        self.load_row(self.top + self.th);
        self.add_row(true);
        self.load_row(self.top);
        self.add_row(false);
        self.top += 1;
    }

    /// For window column `x`: the sum over channels of (window sum)^2 and of the
    /// window sum of squares, accumulated in OpenCV's channel order.
    fn at(&self, x: usize) -> (f64, f64) {
        let (mut mean2, mut sum2) = (0.0_f64, 0.0_f64);
        for c in 0..self.base.channels {
            let s = self.acc_s[c * self.rw + x] as f64;
            mean2 += s * s;
            sum2 += self.acc_q[c * self.rw + x] as f64;
        }
        (mean2, sum2)
    }
}

/// Direct summation beats the FFT only for tiny templates or tiny bases (rough
/// cost model: about `channels + 1` transforms of the whole base).
fn use_direct(base: &Planes, tpl: &Planes) -> bool {
    let (rw, rh) = (base.width - tpl.width + 1, base.height - tpl.height + 1);
    let direct = (tpl.width * tpl.height * base.channels) as f64 * (rw * rh) as f64;
    let n = (base.width * base.height) as f64;
    let fft = n * (base.channels + 1) as f64 * n.log2().max(1.0) * 6.0;
    direct <= fft
}

/// `sum_c sum_{i,j} I_c(x+i, y+j) * (T_c(i, j) - mean(T_c))`, in f64.
fn direct_numerator(base: &Planes, tpl: &Planes, tpl_mean: &[f64]) -> Vec<f64> {
    let (rw, rh) = (base.width - tpl.width + 1, base.height - tpl.height + 1);
    let cn = base.channels;
    let centred: Vec<f64> = tpl
        .data
        .iter()
        .enumerate()
        .map(|(i, v)| f64::from(*v) - tpl_mean[i % cn])
        .collect();
    let row_len = tpl.width * cn;
    let mut out = take(&F64_POOL, rw * rh);
    par_rows(&mut out, rw, |y0, band| {
        for (i, value) in band.iter_mut().enumerate() {
            let (x, y) = (i % rw, y0 + i / rw);
            let mut acc = 0.0;
            for j in 0..tpl.height {
                let start = ((y + j) * base.width + x) * cn;
                let window = &base.data[start..start + row_len];
                let t = &centred[j * row_len..(j + 1) * row_len];
                for (a, b) in window.iter().zip(t) {
                    acc += f64::from(*a) * b;
                }
            }
            *value = acc;
        }
    });
    out
}

/// Upper bound of worker threads for one match.
const MAX_THREADS: usize = 4;

/// Freed work buffers kept for the next match: fresh multi-megabyte buffers cost
/// more in page faults than the FFTs that fill them (measured on Windows).
static F64_POOL: Mutex<Vec<Vec<f64>>> = Mutex::new(Vec::new());
static CPLX_POOL: Mutex<Vec<Vec<Cplx>>> = Mutex::new(Vec::new());
/// Upper bound of the bytes each pool keeps.
const POOL_BYTES: usize = 96 << 20;

/// A zeroed buffer of `len` items, reusing a pooled one when possible.
fn take<T: Copy + Default>(pool: &Mutex<Vec<Vec<T>>>, len: usize) -> Vec<T> {
    let reused = pool.lock().ok().and_then(|mut free| {
        let i = free
            .iter()
            .position(|v| v.capacity() >= len)
            .or_else(|| free.len().checked_sub(1))?;
        Some(free.swap_remove(i))
    });
    let mut buf = reused.unwrap_or_default();
    buf.clear();
    buf.resize(len, T::default());
    buf
}

/// Returns a buffer to its pool (dropped when the pool is full).
fn give_back<T>(pool: &Mutex<Vec<Vec<T>>>, buf: Vec<T>) {
    if let Ok(mut free) = pool.lock() {
        let size = std::mem::size_of::<T>();
        let kept: usize = free.iter().map(|v| v.capacity() * size).sum();
        if kept + buf.capacity() * size <= POOL_BYTES {
            free.push(buf);
        }
    }
}

/// Threads for one match: the machine's parallelism, at most [`MAX_THREADS`].
fn worker_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_THREADS)
}

/// Runs `f(first_row, band)` on contiguous bands of whole rows (`row_len` items
/// each) of `buf`, on up to [`MAX_THREADS`] scoped threads.
fn par_rows<T: Send>(buf: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let rows = buf.len() / row_len.max(1);
    let threads = worker_threads().min(rows);
    if threads <= 1 {
        f(0, buf);
        return;
    }
    let per = rows.div_ceil(threads);
    std::thread::scope(|s| {
        for (i, band) in buf.chunks_mut(per * row_len).enumerate() {
            let f = &f;
            s.spawn(move || f(i * per, band));
        }
    });
}

/// FFT precision: f32 left errors up to 3.6e-4 against OpenCV on the golden
/// screens; f64 keeps them at the level of OpenCV's own rounding.
type Real = f64;
type Cplx = Complex<Real>;

thread_local! {
    static PLANNER: RefCell<FftPlanner<Real>> = RefCell::new(FftPlanner::new());
}

/// Forward and inverse plans of one tile size (`nx` columns, `ny` rows).
struct TileFft {
    nx: usize,
    ny: usize,
    fwd_x: Arc<dyn Fft<Real>>,
    fwd_y: Arc<dyn Fft<Real>>,
    inv_x: Arc<dyn Fft<Real>>,
    inv_y: Arc<dyn Fft<Real>>,
}

impl TileFft {
    fn new(nx: usize, ny: usize) -> Self {
        PLANNER.with(|p| {
            let mut p = p.borrow_mut();
            Self {
                nx,
                ny,
                fwd_x: p.plan_fft_forward(nx),
                fwd_y: p.plan_fft_forward(ny),
                inv_x: p.plan_fft_inverse(nx),
                inv_y: p.plan_fft_inverse(ny),
            }
        })
    }

    fn scratch(&self) -> Vec<Cplx> {
        let len = [&self.fwd_x, &self.fwd_y, &self.inv_x, &self.inv_y]
            .iter()
            .map(|f| f.get_inplace_scratch_len())
            .max()
            .unwrap_or(0);
        take(&CPLX_POOL, len)
    }

    /// `tile` (`ny x nx`, row-major) to its spectrum in `spec`, stored transposed
    /// (`spec[kx * ny + ky]`). `tile` is clobbered.
    fn forward(&self, tile: &mut [Cplx], spec: &mut [Cplx], scratch: &mut [Cplx]) {
        run(&self.fwd_x, tile, scratch);
        transpose(tile, spec, self.ny, self.nx);
        run(&self.fwd_y, spec, scratch);
    }

    /// Inverse of [`Self::forward`] without the `1 / (nx * ny)` scale: `spec` is
    /// clobbered, the `ny x nx` result is written to `tile`.
    fn inverse(&self, spec: &mut [Cplx], tile: &mut [Cplx], scratch: &mut [Cplx]) {
        run(&self.inv_y, spec, scratch);
        transpose(spec, tile, self.nx, self.ny);
        run(&self.inv_x, tile, scratch);
    }
}

fn run(fft: &Arc<dyn Fft<Real>>, buf: &mut [Cplx], scratch: &mut [Cplx]) {
    let len = fft.get_inplace_scratch_len();
    fft.process_with_scratch(buf, &mut scratch[..len]);
}

/// `src` is `rows x cols` row-major; writes its transpose (`cols x rows`) to `dst`.
fn transpose(src: &[Cplx], dst: &mut [Cplx], rows: usize, cols: usize) {
    const BLOCK: usize = 16;
    for r0 in (0..rows).step_by(BLOCK) {
        for c0 in (0..cols).step_by(BLOCK) {
            for r in r0..(r0 + BLOCK).min(rows) {
                for c in c0..(c0 + BLOCK).min(cols) {
                    dst[c * rows + r] = src[r * cols + c];
                }
            }
        }
    }
}

/// Sizes with no prime factor above 5 (fast for `rustfft`) from 8 to `max`.
fn smooth_sizes(max: usize) -> Vec<usize> {
    let mut sizes = Vec::new();
    let mut p2 = 1;
    while p2 <= max {
        let mut p3 = p2;
        while p3 <= max {
            let mut p5 = p3;
            while p5 <= max {
                if p5 >= 8 {
                    sizes.push(p5);
                }
                p5 *= 5;
            }
            p3 *= 3;
        }
        p2 *= 2;
    }
    sizes.sort_unstable();
    sizes
}

/// Tile size `(nx, ny)` of the overlap-save correlation with the least FFT work.
/// A tile of `n` samples yields `n - t + 1` window positions along that axis.
fn choose_tile(w: usize, h: usize, tw: usize, th: usize) -> (usize, usize) {
    let (rw, rh) = (w - tw + 1, h - th + 1);
    let axis = |full: usize, t: usize, valid: usize| -> Vec<(usize, usize)> {
        // (size, tiles); the full length itself is always allowed (one tile).
        let mut out = vec![(full, 1)];
        for n in smooth_sizes(2 * full) {
            if n >= t && n < full + t {
                out.push((n, valid.div_ceil(n - t + 1)));
            }
        }
        out
    };
    let threads = worker_threads() as f64;
    let mut best = (w, h);
    let mut best_cost = f64::INFINITY;
    for &(nx, tx) in &axis(w, tw, rw) {
        for &(ny, ty) in &axis(h, th, rh) {
            let n = (nx * ny) as f64;
            // Two tiles per complex FFT, paired along a row of tiles (or two rows
            // when a row is one tile); each group of tiles is one thread's job.
            let (pairs, groups) = if tx >= 2 {
                (ty * tx.div_ceil(2), ty)
            } else {
                (ty.div_ceil(2), ty.div_ceil(2))
            };
            // Tiles that fit in the L2 cache run faster.
            let cache = if n * 16.0 <= 1.0e6 { 1.0 } else { 1.6 };
            let work = pairs as f64 * n * n.log2() * cache;
            let cost = work / threads.min(groups as f64);
            if cost < best_cost {
                best_cost = cost;
                best = (nx, ny);
            }
        }
    }
    best
}

/// The numerator by overlap-save FFT cross-correlation. The base is cut into
/// tiles of `nx x ny` samples whose windows do not wrap; two tiles travel in one
/// complex FFT (one as the real, one as the imaginary part: the template is real,
/// so the correlation of `A + iB` is `corr(A) + i corr(B)`); the products with the
/// template spectrum are summed over the channels before one inverse FFT. Tiles
/// are spread over threads.
fn fft_numerator(base: &Planes, tpl: &Planes, tpl_mean: &[f64]) -> Vec<f64> {
    let (w, h, cn) = (base.width, base.height, base.channels);
    let (tw, th) = (tpl.width, tpl.height);
    let (rw, rh) = (w - tw + 1, h - th + 1);
    let (nx, ny) = choose_tile(w, h, tw, th);
    let (vx, vy) = (nx - tw + 1, ny - th + 1);
    let fft = TileFft::new(nx, ny);
    let area = nx * ny;

    // Conjugated spectra of the centred template, one per channel.
    let mut scratch = fft.scratch();
    let mut tpl_spec = take(&CPLX_POOL, area * cn);
    let mut tile = take(&CPLX_POOL, area);
    for c in 0..cn {
        tile.fill(Cplx::default());
        for y in 0..th {
            for x in 0..tw {
                tile[y * nx + x].re = f64::from(tpl.at(x, y, c)) - tpl_mean[c];
            }
        }
        let spec = &mut tpl_spec[c * area..(c + 1) * area];
        fft.forward(&mut tile, spec, &mut scratch);
        spec.iter_mut().for_each(|v| *v = v.conj());
    }

    // A constant shift of the base does not change the numerator (the template is
    // centred); removing the channel mean keeps the values small.
    let mut base_mean = [0.0_f64; 3];
    for (c, mean) in base_mean.iter_mut().enumerate().take(cn) {
        let total: u64 = base
            .data
            .iter()
            .skip(c)
            .step_by(cn)
            .map(|v| u64::from(*v))
            .sum();
        *mean = total as f64 / (w * h) as f64;
    }

    let tiles_x = rw.div_ceil(vx);
    // Pair tiles along a row of tiles; with one tile per row, pair two rows.
    let rows_per_group = if tiles_x >= 2 { vy } else { 2 * vy };
    let mut out = take(&F64_POOL, rw * rh);
    let groups: Vec<(usize, &mut [f64])> = out
        .chunks_mut(rows_per_group * rw)
        .enumerate()
        .map(|(i, chunk)| (i * rows_per_group, chunk))
        .collect();
    let threads = worker_threads().min(groups.len());
    let per_thread = groups.len().div_ceil(threads.max(1));
    let mut work: Vec<Vec<(usize, &mut [f64])>> = Vec::new();
    let mut groups = groups.into_iter().peekable();
    while groups.peek().is_some() {
        work.push(groups.by_ref().take(per_thread).collect());
    }

    let ctx = TileCtx {
        base,
        fft: &fft,
        tpl_spec: &tpl_spec,
        base_mean: &base_mean[..cn],
        valid: (vx, vy),
        result: (rw, rh),
    };
    std::thread::scope(|s| {
        for batch in work {
            let ctx = &ctx;
            s.spawn(move || {
                let mut bufs = TileBuffers::new(ctx.fft);
                for (y0, chunk) in batch {
                    ctx.run_group(y0, chunk, &mut bufs);
                }
                bufs.give_back();
            });
        }
    });
    for buf in [tpl_spec, tile, scratch] {
        give_back(&CPLX_POOL, buf);
    }
    out
}

/// What every tile worker reads.
struct TileCtx<'a> {
    base: &'a Planes<'a>,
    fft: &'a TileFft,
    tpl_spec: &'a [Cplx],
    base_mean: &'a [f64],
    /// Window positions per tile along x and y.
    valid: (usize, usize),
    /// Window positions of the whole base along x and y.
    result: (usize, usize),
}

/// Per-thread work buffers.
struct TileBuffers {
    tile: Vec<Cplx>,
    spec: Vec<Cplx>,
    acc: Vec<Cplx>,
    scratch: Vec<Cplx>,
}

impl TileBuffers {
    fn new(fft: &TileFft) -> Self {
        let area = fft.nx * fft.ny;
        Self {
            tile: take(&CPLX_POOL, area),
            spec: take(&CPLX_POOL, area),
            acc: take(&CPLX_POOL, area),
            scratch: fft.scratch(),
        }
    }

    fn give_back(self) {
        for buf in [self.tile, self.spec, self.acc, self.scratch] {
            give_back(&CPLX_POOL, buf);
        }
    }
}

impl TileCtx<'_> {
    /// Fills `chunk` (result rows from `y0`) tile pair by tile pair.
    fn run_group(&self, y0: usize, chunk: &mut [f64], bufs: &mut TileBuffers) {
        let (vx, vy) = self.valid;
        let rw = self.result.0;
        let rows = chunk.len() / rw;
        // Tile origins (in window positions) covering this chunk.
        let mut origins = Vec::new();
        for ty in (y0..y0 + rows).step_by(vy) {
            for tx in (0..rw).step_by(vx) {
                origins.push((tx, ty));
            }
        }
        for pair in origins.chunks(2) {
            self.run_pair(pair, y0, chunk, bufs);
        }
    }

    fn run_pair(
        &self,
        pair: &[(usize, usize)],
        y0: usize,
        chunk: &mut [f64],
        bufs: &mut TileBuffers,
    ) {
        let (nx, ny) = (self.fft.nx, self.fft.ny);
        let (vx, vy) = self.valid;
        let (rw, rh) = self.result;
        let (w, h, cn) = (self.base.width, self.base.height, self.base.channels);
        let area = nx * ny;
        let rows = chunk.len() / rw;
        bufs.acc.fill(Cplx::default());
        for c in 0..cn {
            let mean = self.base_mean[c];
            // The first tile of the pair goes to the real parts, the second (if
            // any) to the imaginary parts; samples outside the base are zero.
            for k in 0..2 {
                let set = |v: &mut Cplx, value: f64| {
                    if k == 0 {
                        v.re = value;
                    } else {
                        v.im = value;
                    }
                };
                for y in 0..ny {
                    let row = &mut bufs.tile[y * nx..(y + 1) * nx];
                    let inside = match pair.get(k) {
                        Some(&(ox, oy)) if oy + y < h => {
                            let line = &self.base.data[(oy + y) * w * cn..(oy + y + 1) * w * cn];
                            let n = nx.min(w - ox);
                            for (x, v) in row[..n].iter_mut().enumerate() {
                                set(v, f64::from(line[(ox + x) * cn + c]) - mean);
                            }
                            n
                        }
                        _ => 0,
                    };
                    row[inside..].iter_mut().for_each(|v| set(v, 0.0));
                }
            }
            self.fft
                .forward(&mut bufs.tile, &mut bufs.spec, &mut bufs.scratch);
            let tpl = &self.tpl_spec[c * area..(c + 1) * area];
            for ((a, s), t) in bufs.acc.iter_mut().zip(&bufs.spec).zip(tpl) {
                *a += s * t;
            }
        }
        self.fft
            .inverse(&mut bufs.acc, &mut bufs.tile, &mut bufs.scratch);
        let scale = 1.0 / area as f64;
        for (k, &(ox, oy)) in pair.iter().enumerate() {
            for y in 0..vy.min(rh - oy).min(y0 + rows - oy) {
                for x in 0..vx.min(rw - ox) {
                    let v = bufs.tile[y * nx + x];
                    let part = if k == 0 { v.re } else { v.im };
                    chunk[(oy - y0 + y) * rw + ox + x] = part * scale;
                }
            }
        }
    }
}
