use crate::image::Image;

const COEF_BITS: u32 = 11;
const COEF_SCALE: f32 = (1 << COEF_BITS) as f32;
const ONE: i32 = 1 << COEF_BITS;
const CHANNELS: usize = 3;

#[derive(Clone, Copy)]
struct Tap {
    index: usize,
    w0: i32,
    w1: i32,
}

fn to_short(v: f32) -> i32 {
    (v.round_ties_even() as i32).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}

fn position(d: usize, scale: f64) -> (i64, f32) {
    let f = ((d as f64 + 0.5) * scale - 0.5) as f32;
    let floor = f.floor();
    (floor as i64, f - floor)
}

fn column_taps(src: usize, dst: usize) -> Vec<Tap> {
    let scale = 1.0 / (dst as f64 / src as f64);
    (0..dst)
        .map(|d| {
            let (mut s, mut frac) = position(d, scale);
            if s < 0 {
                s = 0;
                frac = 0.0;
            }
            if s >= src as i64 - 1 {
                s = src as i64 - 1;
                frac = 0.0;
            }
            Tap {
                index: s as usize,
                w0: to_short((1.0 - frac) * COEF_SCALE),
                w1: to_short(frac * COEF_SCALE),
            }
        })
        .collect()
}

fn row_taps(src: usize, dst: usize) -> Vec<(i64, i32, i32)> {
    let scale = 1.0 / (dst as f64 / src as f64);
    (0..dst)
        .map(|d| {
            let (s, frac) = position(d, scale);
            (
                s,
                to_short((1.0 - frac) * COEF_SCALE),
                to_short(frac * COEF_SCALE),
            )
        })
        .collect()
}

pub fn resize_bilinear(image: &Image, new_width: u32, new_height: u32) -> Image {
    assert!(new_width > 0 && new_height > 0, "empty resize target");
    let (sw, sh) = (image.width as usize, image.height as usize);
    let (dw, dh) = (new_width as usize, new_height as usize);
    if sw == dw && sh == dh {
        return image.clone();
    }
    if sw == dw * 2 && sh == dh * 2 {
        return area_half(image, dw, dh);
    }
    let cols = column_taps(sw, dw);
    let rows = row_taps(sh, dh);
    let src_stride = sw * CHANNELS;

    let horizontal = |y: usize, out: &mut [i32]| {
        let row = &image.data[y * src_stride..(y + 1) * src_stride];
        for (dx, tap) in cols.iter().enumerate() {
            let s0 = tap.index * CHANNELS;
            for c in 0..CHANNELS {
                let a = i32::from(row[s0 + c]);
                out[dx * CHANNELS + c] = if tap.index + 1 < sw {
                    a * tap.w0 + i32::from(row[s0 + CHANNELS + c]) * tap.w1
                } else {
                    a * ONE
                };
            }
        }
    };

    let width = dw * CHANNELS;
    let mut sums: Vec<Option<Vec<i32>>> = vec![None; sh];
    let mut data = vec![0u8; dh * width];
    for (dy, &(sy, b0, b1)) in rows.iter().enumerate() {
        let r0 = sy.clamp(0, sh as i64 - 1) as usize;
        let r1 = (sy + 1).clamp(0, sh as i64 - 1) as usize;
        for r in [r0, r1] {
            if sums[r].is_none() {
                let mut buf = vec![0; width];
                horizontal(r, &mut buf);
                sums[r] = Some(buf);
            }
        }
        let (Some(row0), Some(row1)) = (&sums[r0], &sums[r1]) else {
            unreachable!("rows computed above");
        };
        let out = &mut data[dy * width..(dy + 1) * width];
        for (x, px) in out.iter_mut().enumerate() {
            let v = ((b0 * (row0[x] >> 4)) >> 16) + ((b1 * (row1[x] >> 4)) >> 16) + 2;
            *px = (v >> 2).clamp(0, 255) as u8;
        }
    }
    Image {
        width: new_width,
        height: new_height,
        data,
    }
}

fn area_half(image: &Image, dw: usize, dh: usize) -> Image {
    let stride = image.width as usize * CHANNELS;
    let mut data = Vec::with_capacity(dw * dh * CHANNELS);
    for y in 0..dh {
        let (r0, r1) = (2 * y * stride, (2 * y + 1) * stride);
        for x in 0..dw {
            for c in 0..CHANNELS {
                let i = 2 * x * CHANNELS + c;
                let sum = u32::from(image.data[r0 + i])
                    + u32::from(image.data[r0 + i + CHANNELS])
                    + u32::from(image.data[r1 + i])
                    + u32::from(image.data[r1 + i + CHANNELS]);
                data.push(((sum + 2) >> 2) as u8);
            }
        }
    }
    Image {
        width: dw as u32,
        height: dh as u32,
        data,
    }
}
