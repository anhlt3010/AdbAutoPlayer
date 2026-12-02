use crate::raster::Raster;

const FILLED: u8 = 255;
const BORDER: u8 = 1;

struct Segment {
    y: i64,
    l: i64,
    r: i64,
    prev_l: i64,
    prev_r: i64,
    dir: i64,
}

struct Fill<'a> {
    image: &'a Raster<u8>,
    mask: &'a mut Raster<u8>,
    tolerance: i32,
}

impl Fill<'_> {
    fn masked(&self, x: i64, y: i64) -> bool {
        self.mask.data[((y + 1) * self.mask.width as i64 + x + 1) as usize] != 0
    }

    fn set(&mut self, x: i64, y: i64) {
        let width = self.mask.width as i64;
        self.mask.data[((y + 1) * width + x + 1) as usize] = FILLED;
    }

    fn near(&self, a: (i64, i64), b: (i64, i64)) -> bool {
        let pa = self.image.pixel(a.0 as usize, a.1 as usize);
        let pb = self.image.pixel(b.0 as usize, b.1 as usize);
        pa.iter()
            .zip(pb)
            .all(|(&x, &y)| (i32::from(x) - i32::from(y)).abs() <= self.tolerance)
    }
}

pub fn flood_fill_mask(
    image: &Raster<u8>,
    mask: &mut Raster<u8>,
    seed_x: usize,
    seed_y: usize,
    tolerance: u8,
) {
    let (w, h) = (image.width, image.height);
    assert!(
        mask.width == w + 2 && mask.height == h + 2 && mask.channels == 1,
        "the mask must be 2 pixels larger than the image"
    );
    assert!(seed_x < w && seed_y < h, "seed outside the image");
    let mw = mask.width;
    for x in 0..mw {
        mask.data[x] = BORDER;
        mask.data[(h + 1) * mw + x] = BORDER;
    }
    for y in 0..h + 2 {
        mask.data[y * mw] = BORDER;
        mask.data[y * mw + w + 1] = BORDER;
    }
    let mut fill = Fill {
        image,
        mask,
        tolerance: i32::from(tolerance),
    };
    let (sx, sy) = (seed_x as i64, seed_y as i64);
    if fill.masked(sx, sy) {
        return;
    }
    fill.set(sx, sy);
    let (mut l, mut r) = (sx, sx);
    while !fill.masked(r + 1, sy) && fill.near((r + 1, sy), (r, sy)) {
        r += 1;
        fill.set(r, sy);
    }
    while !fill.masked(l - 1, sy) && fill.near((l - 1, sy), (l, sy)) {
        l -= 1;
        fill.set(l, sy);
    }
    let mut stack = vec![Segment {
        y: sy,
        l,
        r,
        prev_l: r + 1,
        prev_r: r,
        dir: 1,
    }];
    while let Some(segment) = stack.pop() {
        let Segment {
            y: yc,
            l,
            r,
            prev_l,
            prev_r,
            dir,
        } = segment;
        let spans = [(-dir, l, r), (dir, l, prev_l - 1), (dir, prev_r + 1, r)];
        for (d, left, right) in spans {
            let yn = yc + d;
            let mut i = left;
            while i <= right {
                if !fill.masked(i, yn) && fill.near((i, yn), (i, yc)) {
                    let mut j = i;
                    fill.set(i, yn);
                    loop {
                        j -= 1;
                        if fill.masked(j, yn) || !fill.near((j, yn), (j + 1, yn)) {
                            break;
                        }
                        fill.set(j, yn);
                    }
                    loop {
                        i += 1;
                        if fill.masked(i, yn) {
                            break;
                        }
                        let joins = fill.near((i, yn), (i - 1, yn))
                            || (fill.near((i, yn), (i, yc)) && i <= r);
                        if !joins {
                            break;
                        }
                        fill.set(i, yn);
                    }
                    stack.push(Segment {
                        y: yn,
                        l: j + 1,
                        r: i - 1,
                        prev_l: l,
                        prev_r: r,
                        dir: -d,
                    });
                }
                i += 1;
            }
        }
    }
}
