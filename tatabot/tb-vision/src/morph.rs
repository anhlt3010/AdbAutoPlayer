use crate::raster::Raster;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Component {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
    pub area: usize,
}

fn max_filter_line(src: &[u8], dst: &mut [u8], size: usize) {
    let anchor = size / 2;
    let len = src.len();
    for (i, out) in dst.iter_mut().enumerate() {
        let start = i.saturating_sub(anchor);
        let end = (i + size - anchor).min(len);
        *out = src[start..end].iter().copied().max().unwrap_or(0);
    }
}

pub fn dilate_rect(mask: &Raster<u8>, size: usize) -> Raster<u8> {
    let (width, height) = (mask.width, mask.height);
    if size <= 1 || width == 0 || height == 0 {
        return mask.clone();
    }
    let mut rows = vec![0u8; width * height];
    for y in 0..height {
        let line = y * width..(y + 1) * width;
        max_filter_line(&mask.data[line.clone()], &mut rows[line], size);
    }
    let mut data = vec![0u8; width * height];
    let mut column = vec![0u8; height];
    let mut filtered = vec![0u8; height];
    for x in 0..width {
        for y in 0..height {
            column[y] = rows[y * width + x];
        }
        max_filter_line(&column, &mut filtered, size);
        for y in 0..height {
            data[y * width + x] = filtered[y];
        }
    }
    Raster {
        width,
        height,
        channels: 1,
        data,
    }
}

pub fn connected_components(mask: &Raster<u8>) -> Vec<Component> {
    let (width, height) = (mask.width, mask.height);
    let mut seen = vec![false; width * height];
    let mut found: Vec<((usize, usize), Component)> = Vec::new();
    let mut stack = Vec::new();
    for start in 0..width * height {
        if seen[start] || mask.data[start] == 0 {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut left, mut top, mut right, mut bottom) = (usize::MAX, usize::MAX, 0, 0);
        let mut area = 0;
        let mut key = (usize::MAX, usize::MAX);
        while let Some(at) = stack.pop() {
            let (x, y) = (at % width, at / width);
            area += 1;
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            key = key.min((y / 2, x / 2));
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let next = ny * width + nx;
                    if !seen[next] && mask.data[next] != 0 {
                        seen[next] = true;
                        stack.push(next);
                    }
                }
            }
        }
        found.push((
            key,
            Component {
                left,
                top,
                width: right - left + 1,
                height: bottom - top + 1,
                area,
            },
        ));
    }
    found.sort_by_key(|(key, _)| *key);
    found.into_iter().map(|(_, component)| component).collect()
}
