use crate::raster::Raster;

const COEF_SCALE: f32 = 2048.0;
const ONE: i32 = 2048;

#[derive(Clone, Copy)]
struct Decimate {
    si: usize,
    di: usize,
    alpha: f32,
}

fn decimate_table(ssize: usize, dsize: usize, cn: usize, scale: f64) -> Vec<Decimate> {
    let mut tab = Vec::new();
    for dx in 0..dsize {
        let fsx1 = dx as f64 * scale;
        let fsx2 = fsx1 + scale;
        let cell = scale.min(ssize as f64 - fsx1);
        let mut sx1 = fsx1.ceil() as i64;
        let mut sx2 = fsx2.floor() as i64;
        sx2 = sx2.min(ssize as i64 - 1);
        sx1 = sx1.min(sx2);
        if sx1 as f64 - fsx1 > 1e-3 {
            tab.push(Decimate {
                di: dx * cn,
                si: (sx1 - 1) as usize * cn,
                alpha: ((sx1 as f64 - fsx1) / cell) as f32,
            });
        }
        for sx in sx1..sx2 {
            tab.push(Decimate {
                di: dx * cn,
                si: sx as usize * cn,
                alpha: (1.0 / cell) as f32,
            });
        }
        if fsx2 - sx2 as f64 > 1e-3 {
            tab.push(Decimate {
                di: dx * cn,
                si: sx2 as usize * cn,
                alpha: ((fsx2 - sx2 as f64).min(1.0).min(cell) / cell) as f32,
            });
        }
    }
    tab
}

fn decimate<T: Copy + Into<f32>>(
    src: &Raster<T>,
    dw: usize,
    dh: usize,
    scale_x: f64,
    scale_y: f64,
    mut store: impl FnMut(usize, &[f32]),
) {
    let cn = src.channels;
    let xtab = decimate_table(src.width, dw, cn, scale_x);
    let ytab = decimate_table(src.height, dh, 1, scale_y);
    let width = dw * cn;
    let row_len = src.width * cn;
    let mut buf = vec![0f32; width];
    let mut sum = vec![0f32; width];
    let mut prev_dy = ytab.first().map_or(0, |t| t.di);
    for entry in &ytab {
        let (beta, dy, sy) = (entry.alpha, entry.di, entry.si);
        let row = &src.data[sy * row_len..(sy + 1) * row_len];
        buf.fill(0.0);
        for t in &xtab {
            for c in 0..cn {
                buf[t.di + c] += row[t.si + c].into() * t.alpha;
            }
        }
        if dy != prev_dy {
            store(prev_dy, &sum);
            for (s, b) in sum.iter_mut().zip(&buf) {
                *s = beta * b;
            }
            prev_dy = dy;
        } else {
            for (s, b) in sum.iter_mut().zip(&buf) {
                *s += beta * b;
            }
        }
    }
    store(prev_dy, &sum);
}

fn saturate_u8(v: f32) -> u8 {
    v.round_ties_even().clamp(0.0, 255.0) as u8
}

fn scales(sw: usize, sh: usize, dw: usize, dh: usize) -> (f64, f64, i64, i64, bool) {
    let inv_x = dw as f64 / sw as f64;
    let inv_y = dh as f64 / sh as f64;
    let (scale_x, scale_y) = (1.0 / inv_x, 1.0 / inv_y);
    let (ix, iy) = (
        scale_x.round_ties_even() as i64,
        scale_y.round_ties_even() as i64,
    );
    let fast =
        (scale_x - ix as f64).abs() < f64::EPSILON && (scale_y - iy as f64).abs() < f64::EPSILON;
    (scale_x, scale_y, ix, iy, fast)
}

pub fn resize_area(src: &Raster<u8>, dw: usize, dh: usize) -> Raster<u8> {
    assert!(
        dw > 0 && dh > 0 && src.width > 0 && src.height > 0,
        "empty resize"
    );
    let (sw, sh, cn) = (src.width, src.height, src.channels);
    if sw == dw && sh == dh {
        return src.clone();
    }
    let (scale_x, scale_y, ix, iy, fast) = scales(sw, sh, dw, dh);
    if scale_x < 1.0 || scale_y < 1.0 {
        return linear_area_u8(src, dw, dh, scale_x, scale_y);
    }
    let mut out = Raster::filled(dw, dh, cn, 0u8);
    if fast {
        let (ix, iy) = (ix as usize, iy as usize);
        let two = ix == 2 && iy == 2 && matches!(cn, 1 | 3 | 4);
        let scale = 1.0f32 / (ix * iy) as f32;
        for dy in 0..dh {
            for dx in 0..dw {
                for c in 0..cn {
                    let mut total = 0i32;
                    for sy in 0..iy {
                        for sx in 0..ix {
                            total += i32::from(src.at(dx * ix + sx, dy * iy + sy, c));
                        }
                    }
                    out.data[(dy * dw + dx) * cn + c] = if two {
                        ((total + 2) >> 2) as u8
                    } else {
                        saturate_u8(total as f32 * scale)
                    };
                }
            }
        }
        return out;
    }
    let width = dw * cn;
    decimate(src, dw, dh, scale_x, scale_y, |dy, sum| {
        for (d, s) in out.data[dy * width..(dy + 1) * width].iter_mut().zip(sum) {
            *d = saturate_u8(*s);
        }
    });
    out
}

pub fn resize_area_f32(src: &Raster<f32>, dw: usize, dh: usize) -> Raster<f32> {
    assert!(
        dw > 0 && dh > 0 && src.width > 0 && src.height > 0,
        "empty resize"
    );
    let (sw, sh, cn) = (src.width, src.height, src.channels);
    if sw == dw && sh == dh {
        return src.clone();
    }
    let (scale_x, scale_y, ix, iy, fast) = scales(sw, sh, dw, dh);
    assert!(
        scale_x >= 1.0 && scale_y >= 1.0,
        "float area resize only shrinks"
    );
    let mut out = Raster::filled(dw, dh, cn, 0f32);
    if fast {
        let (ix, iy) = (ix as usize, iy as usize);
        let area = ix * iy;
        let scale = 1.0f32 / area as f32;
        let offsets: Vec<(usize, usize)> = (0..iy)
            .flat_map(|sy| (0..ix).map(move |sx| (sx, sy)))
            .collect();
        let vector = ix == 2 && iy == 2 && cn == 1;
        let lanes = 4;
        let vector_end = if vector { dw / lanes * lanes } else { 0 };
        for dy in 0..dh {
            for dx in 0..dw {
                for c in 0..cn {
                    let px = |(sx, sy): (usize, usize)| src.at(dx * ix + sx, dy * iy + sy, c);
                    let value = if dx < vector_end {
                        ((px((0, 0)) + px((1, 0))) + (px((0, 1)) + px((1, 1)))) * 0.25
                    } else {
                        let mut total = 0f32;
                        let mut k = 0;
                        while k + 4 <= area {
                            total += px(offsets[k])
                                + px(offsets[k + 1])
                                + px(offsets[k + 2])
                                + px(offsets[k + 3]);
                            k += 4;
                        }
                        while k < area {
                            total += px(offsets[k]);
                            k += 1;
                        }
                        total * scale
                    };
                    out.data[(dy * dw + dx) * cn + c] = value;
                }
            }
        }
        return out;
    }
    let width = dw * cn;
    decimate(src, dw, dh, scale_x, scale_y, |dy, sum| {
        out.data[dy * width..(dy + 1) * width].copy_from_slice(sum);
    });
    out
}

fn coefficients(d: usize, scale: f64, inv: f64) -> (i64, f32) {
    let s = (d as f64 * scale).floor() as i64;
    let f = ((d + 1) as f64 - (s + 1) as f64 * inv) as f32;
    let f = if f <= 0.0 { 0.0 } else { f - f.floor() };
    (s, f)
}

fn to_short(v: f32) -> i32 {
    (v.round_ties_even() as i32).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}

fn linear_area_u8(
    src: &Raster<u8>,
    dw: usize,
    dh: usize,
    scale_x: f64,
    scale_y: f64,
) -> Raster<u8> {
    let (sw, sh, cn) = (src.width, src.height, src.channels);
    let (inv_x, inv_y) = (1.0 / scale_x, 1.0 / scale_y);
    let cols: Vec<(usize, i32, i32, bool)> = (0..dw)
        .map(|dx| {
            let (mut sx, mut fx) = coefficients(dx, scale_x, inv_x);
            let edge = sx + 1 >= sw as i64;
            if sx >= sw as i64 - 1 {
                fx = 0.0;
                sx = sw as i64 - 1;
            }
            (
                sx as usize,
                to_short((1.0 - fx) * COEF_SCALE),
                to_short(fx * COEF_SCALE),
                edge,
            )
        })
        .collect();
    let mut first_edge = dw;
    for (dx, col) in cols.iter().enumerate() {
        if col.3 {
            first_edge = first_edge.min(dx);
        }
    }
    let row_len = sw * cn;
    let horizontal = |y: usize| -> Vec<i32> {
        let row = &src.data[y * row_len..(y + 1) * row_len];
        let mut out = vec![0i32; dw * cn];
        for (dx, &(sx, a0, a1, _)) in cols.iter().enumerate() {
            for c in 0..cn {
                let s0 = i32::from(row[sx * cn + c]);
                out[dx * cn + c] = if dx < first_edge {
                    s0 * a0 + i32::from(row[(sx + 1) * cn + c]) * a1
                } else {
                    s0 * ONE
                };
            }
        }
        out
    };
    let mut cache: Vec<Option<Vec<i32>>> = vec![None; sh];
    let mut out = Raster::filled(dw, dh, cn, 0u8);
    let width = dw * cn;
    for dy in 0..dh {
        let (sy, fy) = coefficients(dy, scale_y, inv_y);
        let b0 = to_short((1.0 - fy) * COEF_SCALE);
        let b1 = to_short(fy * COEF_SCALE);
        let r0 = sy.clamp(0, sh as i64 - 1) as usize;
        let r1 = (sy + 1).clamp(0, sh as i64 - 1) as usize;
        for r in [r0, r1] {
            if cache[r].is_none() {
                cache[r] = Some(horizontal(r));
            }
        }
        let (Some(row0), Some(row1)) = (&cache[r0], &cache[r1]) else {
            unreachable!("rows computed above");
        };
        for (x, px) in out.data[dy * width..(dy + 1) * width]
            .iter_mut()
            .enumerate()
        {
            let v = ((b0 * (row0[x] >> 4)) >> 16) + ((b1 * (row1[x] >> 4)) >> 16) + 2;
            *px = (v >> 2).clamp(0, 255) as u8;
        }
    }
    out
}
