use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use tb_core::{Result, TbError};

use crate::raster::Raster;

type Cplx = Complex<f64>;

fn smooth_at_least(n: usize) -> usize {
    let mut m = n.max(1);
    loop {
        let mut r = m;
        for p in [2, 3, 5] {
            while r.is_multiple_of(p) {
                r /= p;
            }
        }
        if r == 1 {
            return m;
        }
        m += 1;
    }
}

struct Fft2 {
    nx: usize,
    ny: usize,
    row_fwd: Arc<dyn Fft<f64>>,
    col_fwd: Arc<dyn Fft<f64>>,
    row_inv: Arc<dyn Fft<f64>>,
    col_inv: Arc<dyn Fft<f64>>,
}

impl Fft2 {
    fn new(width: usize, height: usize) -> Self {
        let (nx, ny) = (smooth_at_least(width), smooth_at_least(height));
        let mut planner = FftPlanner::new();
        Self {
            nx,
            ny,
            row_fwd: planner.plan_fft_forward(nx),
            col_fwd: planner.plan_fft_forward(ny),
            row_inv: planner.plan_fft_inverse(nx),
            col_inv: planner.plan_fft_inverse(ny),
        }
    }

    fn forward(&self, data: &[f64], width: usize, height: usize) -> Vec<Cplx> {
        let (nx, ny) = (self.nx, self.ny);
        let mut rows = vec![Cplx::default(); nx * ny];
        for y in 0..height {
            for x in 0..width {
                rows[y * nx + x].re = data[y * width + x];
            }
        }
        for row in rows.chunks_mut(nx).take(height) {
            self.row_fwd.process(row);
        }
        let mut cols = vec![Cplx::default(); nx * ny];
        for y in 0..ny {
            for x in 0..nx {
                cols[x * ny + y] = rows[y * nx + x];
            }
        }
        self.col_fwd.process(&mut cols);
        cols
    }

    fn correlate(&self, image: &[Cplx], kernel: &[Cplx], valid: (usize, usize)) -> Vec<f64> {
        let mut product: Vec<Cplx> = image
            .iter()
            .zip(kernel)
            .map(|(a, b)| a * b.conj())
            .collect();
        self.inverse(&mut product, valid)
    }

    fn inverse(&self, cols: &mut [Cplx], valid: (usize, usize)) -> Vec<f64> {
        let (nx, ny) = (self.nx, self.ny);
        self.col_inv.process(cols);
        let mut rows = vec![Cplx::default(); nx * ny];
        for x in 0..nx {
            for y in 0..ny {
                rows[y * nx + x] = cols[x * ny + y];
            }
        }
        let (vw, vh) = valid;
        let scale = 1.0 / (nx * ny) as f64;
        let mut out = Vec::with_capacity(vw * vh);
        for row in rows.chunks_mut(nx).take(vh) {
            self.row_inv.process(row);
            out.extend(row[..vw].iter().map(|v| v.re * scale));
        }
        out
    }
}

fn check(base: (usize, usize), tpl: (usize, usize)) -> Result<(usize, usize)> {
    if tpl.0 == 0 || tpl.1 == 0 {
        return Err(TbError::InvalidInput("empty template image".into()));
    }
    if tpl.0 > base.0 || tpl.1 > base.1 {
        return Err(TbError::TemplateTooLarge {
            base_width: base.0 as u32,
            base_height: base.1 as u32,
            template_width: tpl.0 as u32,
            template_height: tpl.1 as u32,
        });
    }
    Ok((base.0 - tpl.0 + 1, base.1 - tpl.1 + 1))
}

fn window_sums(data: &[f64], width: usize, height: usize, tw: usize, th: usize) -> Vec<f64> {
    let iw = width + 1;
    let mut integral = vec![0f64; iw * (height + 1)];
    for y in 0..height {
        let mut row = 0f64;
        for x in 0..width {
            row += data[y * width + x];
            integral[(y + 1) * iw + x + 1] = integral[y * iw + x + 1] + row;
        }
    }
    let (rw, rh) = (width - tw + 1, height - th + 1);
    let mut out = Vec::with_capacity(rw * rh);
    for y in 0..rh {
        for x in 0..rw {
            out.push(
                integral[(y + th) * iw + x + tw]
                    - integral[y * iw + x + tw]
                    - integral[(y + th) * iw + x]
                    + integral[y * iw + x],
            );
        }
    }
    out
}

fn normed_score(num: f64, wnd_mean2: f64, wnd_sum2: f64, templ_norm: f64) -> f32 {
    let diff2 = (wnd_sum2 - wnd_mean2).max(0.0);
    let t = if diff2 <= 0.5_f64.min(10.0 * f64::from(f32::EPSILON) * wnd_sum2) {
        0.0
    } else {
        diff2.sqrt() * templ_norm
    };
    let score = if num.abs() < t {
        num / t
    } else if num.abs() < t * 1.125 {
        num.signum()
    } else {
        0.0
    };
    score as f32
}

pub fn match_template_f32(base: &Raster<f32>, tpl: &Raster<f32>) -> Result<Raster<f32>> {
    if base.channels != 1 || tpl.channels != 1 {
        return Err(TbError::InvalidInput(
            "float template matching takes single-channel images".into(),
        ));
    }
    let (rw, rh) = check((base.width, base.height), (tpl.width, tpl.height))?;
    let area = (tpl.width * tpl.height) as f64;
    let inv_area = 1.0 / area;
    let t: Vec<f64> = tpl.data.iter().map(|&v| f64::from(v)).collect();
    let mean = t.iter().sum::<f64>() * inv_area;
    let var = t.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() * inv_area;
    if var < f64::EPSILON {
        return Ok(Raster::filled(rw, rh, 1, 1.0));
    }
    let templ_norm = var.sqrt() / inv_area.sqrt();
    let centred: Vec<f64> = t.iter().map(|v| v - mean).collect();
    let b: Vec<f64> = base.data.iter().map(|&v| f64::from(v)).collect();
    let squares: Vec<f64> = b.iter().map(|v| v * v).collect();
    let fft = Fft2::new(base.width, base.height);
    let numerator = fft.correlate(
        &fft.forward(&b, base.width, base.height),
        &fft.forward(&centred, tpl.width, tpl.height),
        (rw, rh),
    );
    let sums = window_sums(&b, base.width, base.height, tpl.width, tpl.height);
    let sums2 = window_sums(&squares, base.width, base.height, tpl.width, tpl.height);
    let data = (0..rw * rh)
        .map(|i| {
            normed_score(
                numerator[i],
                sums[i] * sums[i] * inv_area,
                sums2[i],
                templ_norm,
            )
        })
        .collect();
    Raster::new(rw, rh, 1, data)
}

pub fn match_template_masked(
    base: &Raster<u8>,
    tpl: &Raster<u8>,
    mask: &[bool],
) -> Result<Raster<f32>> {
    let cn = base.channels;
    if tpl.channels != cn || mask.len() != tpl.width * tpl.height {
        return Err(TbError::InvalidInput(
            "masked matching needs equal channels and a mask of the template size".into(),
        ));
    }
    let (rw, rh) = check((base.width, base.height), (tpl.width, tpl.height))?;
    let (bw, bh, tw, th) = (base.width, base.height, tpl.width, tpl.height);
    let m: Vec<f64> = mask.iter().map(|&v| if v { 1.0 } else { 0.0 }).collect();
    let n: f64 = m.iter().sum();
    let fft = Fft2::new(bw, bh);
    let mask_spec = fft.forward(&m, tw, th);
    let mut numerator = vec![0f64; rw * rh];
    let mut variance = vec![0f64; rw * rh];
    let mut templ_norm2 = 0f64;
    for c in 0..cn {
        let plane: Vec<f64> = (0..bw * bh)
            .map(|i| f64::from(base.data[i * cn + c]))
            .collect();
        let squares: Vec<f64> = plane.iter().map(|v| v * v).collect();
        let masked_tpl: Vec<f64> = (0..tw * th)
            .map(|i| m[i] * f64::from(tpl.data[i * cn + c]))
            .collect();
        let t_mean = masked_tpl.iter().sum::<f64>() / n;
        templ_norm2 += (0..tw * th)
            .map(|i| {
                let v = m[i] * (f64::from(tpl.data[i * cn + c]) - t_mean);
                v * v
            })
            .sum::<f64>();
        let plane_spec = fft.forward(&plane, bw, bh);
        let cross = fft.correlate(&plane_spec, &fft.forward(&masked_tpl, tw, th), (rw, rh));
        let sum1 = fft.correlate(&plane_spec, &mask_spec, (rw, rh));
        let sum2 = fft.correlate(&fft.forward(&squares, bw, bh), &mask_spec, (rw, rh));
        for i in 0..rw * rh {
            let (cross, s1, s2) = (cross[i].round(), sum1[i].round(), sum2[i].round());
            numerator[i] += cross - t_mean * s1;
            variance[i] += s2 - s1 * s1 / n;
        }
    }
    let data = numerator
        .iter()
        .zip(&variance)
        .map(|(num, var)| (num / (var.sqrt() * templ_norm2.sqrt())) as f32)
        .collect();
    Raster::new(rw, rh, 1, data)
}
