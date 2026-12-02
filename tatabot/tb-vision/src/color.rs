use std::sync::OnceLock;

use crate::image::Image;
use crate::raster::Raster;

const HSV_SHIFT: u32 = 12;
const HUE_RANGE: i32 = 180;

struct HsvTables {
    sdiv: [i32; 256],
    hdiv: [i32; 256],
}

fn tables() -> &'static HsvTables {
    static TABLES: OnceLock<HsvTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut sdiv = [0; 256];
        let mut hdiv = [0; 256];
        for i in 1..256 {
            sdiv[i] = ((255 << HSV_SHIFT) as f64 / i as f64).round_ties_even() as i32;
            hdiv[i] = ((HUE_RANGE << HSV_SHIFT) as f64 / (6.0 * i as f64)).round_ties_even() as i32;
        }
        HsvTables { sdiv, hdiv }
    })
}

pub fn hsv_of(b: u8, g: u8, r: u8) -> [u8; 3] {
    let t = tables();
    let (b, g, r) = (i32::from(b), i32::from(g), i32::from(r));
    let v = b.max(g).max(r);
    let vmin = b.min(g).min(r);
    let diff = v - vmin;
    let half = 1 << (HSV_SHIFT - 1);
    let s = (diff * t.sdiv[v as usize] + half) >> HSV_SHIFT;
    let h = if v == r {
        g - b
    } else if v == g {
        b - r + 2 * diff
    } else {
        r - g + 4 * diff
    };
    let mut h = (h * t.hdiv[diff as usize] + half) >> HSV_SHIFT;
    if h < 0 {
        h += HUE_RANGE;
    }
    [h.clamp(0, 255) as u8, s as u8, v as u8]
}

pub fn bgr_to_hsv(image: &Image) -> Raster<u8> {
    let data = image
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|p| hsv_of(p[0], p[1], p[2]))
        .collect();
    Raster {
        width: image.width as usize,
        height: image.height as usize,
        channels: 3,
        data,
    }
}

pub fn in_range_hsv(image: &Image, lower: [u8; 3], upper: [u8; 3]) -> Raster<u8> {
    let data = image
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| {
            let hsv = hsv_of(p[0], p[1], p[2]);
            u8::from((0..3).all(|c| lower[c] <= hsv[c] && hsv[c] <= upper[c]))
        })
        .collect();
    Raster {
        width: image.width as usize,
        height: image.height as usize,
        channels: 1,
        data,
    }
}
