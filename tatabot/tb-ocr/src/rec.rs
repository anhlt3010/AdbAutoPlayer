//! Text recogniser of rapidocr (`ch_ppocr_rec`, shape `3x48x320`, batches of 6) and
//! its CTC decoding.

use tb_vision::{resize_bilinear, Image};

/// `Rec.rec_batch_num`.
pub const BATCH: usize = 6;
/// Input height.
pub const HEIGHT: u32 = 48;
/// Base input width.
pub const WIDTH: u32 = 320;

/// Resizes to `resized_w x height`, normalises to `(x / 255 - 0.5) / 0.5` in
/// float32 and pads with zeros to `padded_w` (CHW, BGR order).
pub fn normalize_padded(image: &Image, resized_w: u32, height: u32, padded_w: u32) -> Vec<f32> {
    let resized = resize_bilinear(image, resized_w, height);
    let (rw, h, pw) = (resized_w as usize, height as usize, padded_w as usize);
    let mut out = vec![0f32; 3 * h * pw];
    for y in 0..h {
        for x in 0..rw {
            let i = (y * rw + x) * 3;
            for c in 0..3 {
                let v = f32::from(resized.data[i + c]) / 255.0;
                out[(c * h + y) * pw + x] = (v - 0.5) / 0.5;
            }
        }
    }
    out
}

/// `TextRecognizer.resize_norm_img` for a batch whose widest ratio is `max_wh_ratio`.
pub fn normalize(image: &Image, max_wh_ratio: f64) -> Vec<f32> {
    let img_w = (f64::from(HEIGHT) * max_wh_ratio) as u32;
    let ratio = f64::from(image.width) / f64::from(image.height);
    let wanted = (f64::from(HEIGHT) * ratio).ceil();
    let resized_w = if wanted > f64::from(img_w) {
        img_w
    } else {
        wanted as u32
    };
    normalize_padded(image, resized_w, HEIGHT, img_w)
}

/// Python `round(x, 5)` (correctly rounded, half to even on the exact value).
fn py_round5(x: f64) -> f64 {
    format!("{x:.5}").parse().unwrap_or(x)
}

/// NumPy `ndarray.round(5)`: `rint(x * 1e5) / 1e5`.
fn np_round5(x: f64) -> f64 {
    (x * 1e5).round_ties_even() / 1e5
}

/// `CTCLabelDecode` of one sequence: `steps x classes` probabilities to text and
/// score. `chars[0]` is the CTC blank.
pub fn ctc_decode(probs: &[f32], steps: usize, classes: usize, chars: &[String]) -> (String, f64) {
    let mut text = String::new();
    let mut confs: Vec<f64> = Vec::new();
    let mut prev: Option<usize> = None;
    for t in 0..steps {
        let row = &probs[t * classes..(t + 1) * classes];
        let (mut best, mut best_p) = (0usize, row[0]);
        for (i, &p) in row.iter().enumerate().skip(1) {
            if p > best_p {
                best = i;
                best_p = p;
            }
        }
        let duplicate = prev == Some(best);
        prev = Some(best);
        if duplicate || best == 0 {
            continue;
        }
        text.push_str(&chars[best]);
        confs.push(py_round5(f64::from(best_p)));
    }
    if confs.is_empty() {
        confs.push(0.0);
    }
    let mean = pairwise_sum(&confs) / confs.len() as f64;
    (text, np_round5(mean))
}

/// NumPy's pairwise summation of a float64 array (`np.mean` numerator).
fn pairwise_sum(a: &[f64]) -> f64 {
    const BLOCK: usize = 128;
    let n = a.len();
    if n < 8 {
        let mut res = 0.0;
        for &v in a {
            res += v;
        }
        res
    } else if n <= BLOCK {
        let mut r = [0f64; 8];
        r.copy_from_slice(&a[..8]);
        let mut i = 8;
        while i < n - (n % 8) {
            for k in 0..8 {
                r[k] += a[i + k];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        while i < n {
            res += a[i];
            i += 1;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        pairwise_sum(&a[..n2]) + pairwise_sum(&a[n2..])
    }
}
