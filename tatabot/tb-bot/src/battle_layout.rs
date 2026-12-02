use tb_core::{BoxRegion, Point, Result, TbError};
use tb_vision::{resize_bilinear, Image};

use crate::card_recognition::Element;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Bounds {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn region(&self) -> BoxRegion {
        BoxRegion::new(
            Point::new(self.left, self.top),
            self.right - self.left,
            self.bottom - self.top,
        )
    }

    pub const fn to_array(&self) -> [i32; 4] {
        [self.left, self.top, self.right, self.bottom]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub field_columns_x: &'static [i32],
    pub field_rows_y: &'static [i32],
    pub max_deployed: usize,
    pub tray_columns_x: &'static [i32],
    pub tray_rows_y: &'static [i32],
    pub card_size: (i32, i32),
    pub tray_box: Bounds,
    pub card_band_rows: (i32, i32),
    pub card_width_range: (i32, i32),
    pub scroll_y: i32,
    pub scroll_from_x: i32,
    pub scroll_to_x: i32,
    pub clear_field_point: Point,
    pub counter_box: Bounds,
    pub stage_label_box: Bounds,
    pub has_element_filter: bool,
}

pub const FIELD_COLUMNS_X: [i32; 5] = [300, 420, 540, 660, 780];
pub const FIELD_ROWS_Y: [i32; 5] = [490, 610, 730, 850, 970];
pub const MAX_DEPLOYED: usize = 15;
pub const DRAG_MAX_RATIO: f64 = 0.5;
pub const TRAY_COLUMNS_X: [i32; 6] = [110, 288, 466, 644, 822, 1000];
pub const TRAY_ROWS_Y: [i32; 2] = [1285, 1480];
pub const CARD_SIZE: (i32, i32) = (160, 190);
pub const ELEMENT_ICON_BOX: Bounds = Bounds::new(2, 2, 58, 50);
pub const CARD_ART_BOX: Bounds = Bounds::new(50, 52, 158, 162);
pub const TRAY_BOX: Bounds = Bounds::new(20, 1180, 1040, 1590);
pub const ALL_FILTER_POINT: Point = Point::new(90, 1665);
pub const CLEAR_FIELD_POINT: Point = Point::new(1000, 880);
pub const STAGE_LABEL_BOX: Bounds = Bounds::new(380, 25, 550, 95);
pub const COUNTER_BOX: Bounds = Bounds::new(300, 1110, 500, 1170);

const CARD_BAND_ROWS: (i32, i32) = (1200, 1370);
const GAP_MIN_BRIGHTNESS: u8 = 200;
const GAP_MIN_FRACTION: f64 = 0.9;
const CARD_WIDTH_RANGE: (i32, i32) = (154, 166);

pub const BATTLE_LAYOUT: Layout = Layout {
    field_columns_x: &FIELD_COLUMNS_X,
    field_rows_y: &FIELD_ROWS_Y,
    max_deployed: MAX_DEPLOYED,
    tray_columns_x: &TRAY_COLUMNS_X,
    tray_rows_y: &TRAY_ROWS_Y,
    card_size: CARD_SIZE,
    tray_box: TRAY_BOX,
    card_band_rows: CARD_BAND_ROWS,
    card_width_range: CARD_WIDTH_RANGE,
    scroll_y: 1383,
    scroll_from_x: 900,
    scroll_to_x: 400,
    clear_field_point: CLEAR_FIELD_POINT,
    counter_box: COUNTER_BOX,
    stage_label_box: STAGE_LABEL_BOX,
    has_element_filter: true,
};

pub const DOJO_LAYOUT: Layout = Layout {
    field_columns_x: &[429, 541, 654],
    field_rows_y: &[634, 747, 860, 974],
    max_deployed: 5,
    tray_columns_x: &[132, 337, 554, 771, 989],
    tray_rows_y: &[1354, 1598],
    card_size: (194, 232),
    tray_box: Bounds::new(20, 1230, 1050, 1725),
    card_band_rows: (1255, 1420),
    card_width_range: (178, 198),
    scroll_y: 1468,
    scroll_from_x: 900,
    scroll_to_x: 400,
    clear_field_point: Point::new(1000, 1040),
    counter_box: Bounds::new(100, 1130, 630, 1210),
    stage_label_box: Bounds::new(500, 45, 640, 110),
    has_element_filter: false,
};

impl Element {
    pub const fn filter_point(self) -> Point {
        match self {
            Self::Water => Point::new(240, 1665),
            Self::Fire => Point::new(360, 1665),
            Self::Grass => Point::new(480, 1665),
            Self::Rock => Point::new(600, 1665),
            Self::Lightning => Point::new(720, 1665),
        }
    }
}

pub fn cell_center(layout: &Layout, row: usize, col: usize) -> Result<Point> {
    let (rows, columns) = (layout.field_rows_y, layout.field_columns_x);
    if !(1..=rows.len()).contains(&row) || !(1..=columns.len()).contains(&col) {
        return Err(TbError::InvalidInput(format!(
            "Cell ({row}, {col}) is outside the {}x{} field.",
            columns.len(),
            rows.len()
        )));
    }
    Ok(Point::new(columns[col - 1], rows[row - 1]))
}

pub fn tray_slots(layout: &Layout) -> Vec<Point> {
    layout
        .tray_rows_y
        .iter()
        .flat_map(|&y| layout.tray_columns_x.iter().map(move |&x| Point::new(x, y)))
        .collect()
}

pub fn card_box(layout: &Layout, center: Point) -> Bounds {
    let (width, height) = layout.card_size;
    let left = center.x - width / 2;
    let top = center.y - height / 2;
    Bounds::new(left, top, left + width, top + height)
}

pub fn card_image(screenshot: &Image, layout: &Layout, center: Point) -> Result<Image> {
    let crop = screenshot.crop(card_box(layout, center).region())?;
    if layout.card_size == BATTLE_LAYOUT.card_size {
        return Ok(crop);
    }
    let (width, height) = BATTLE_LAYOUT.card_size;
    Ok(resize_bilinear(&crop, width as u32, height as u32))
}

pub fn find_card_lefts(screenshot: &Image, layout: &Layout) -> Vec<i32> {
    let (top, bottom) = layout.card_band_rows;
    let top = top.clamp(0, screenshot.height as i32) as usize;
    let bottom = bottom.clamp(0, screenshot.height as i32) as usize;
    let width = screenshot.width as usize;
    let rows = bottom.saturating_sub(top);
    let mut bright = vec![0usize; width];
    for y in top..bottom {
        let line = &screenshot.data[y * width * 3..(y + 1) * width * 3];
        for (count, px) in bright.iter_mut().zip(line.as_chunks::<3>().0) {
            if px.iter().min().copied().unwrap_or(0) > GAP_MIN_BRIGHTNESS {
                *count += 1;
            }
        }
    }
    let is_gap: Vec<bool> = bright
        .iter()
        .map(|&count| rows > 0 && count as f64 / rows as f64 > GAP_MIN_FRACTION)
        .collect();
    let (min_width, max_width) = layout.card_width_range;
    let mut lefts = Vec::new();
    let mut x = 0;
    while x < is_gap.len() {
        if is_gap[x] {
            x += 1;
            continue;
        }
        let start = x;
        while x < is_gap.len() && !is_gap[x] {
            x += 1;
        }
        let run = (x - start) as i32;
        if (min_width..=max_width).contains(&run) {
            lefts.push(start as i32);
        }
    }
    lefts
}

pub fn cell_at(layout: &Layout, point: Point) -> Option<(usize, usize)> {
    let row = layout.field_rows_y.iter().position(|&y| y == point.y)?;
    let col = layout.field_columns_x.iter().position(|&x| x == point.x)?;
    Some((row + 1, col + 1))
}

fn is_steep(start: Point, end: Point) -> bool {
    f64::from((end.x - start.x).abs()) <= DRAG_MAX_RATIO * f64::from((end.y - start.y).abs())
}

pub fn plan_drag(
    layout: &Layout,
    card: Point,
    row: usize,
    col: usize,
    occupied: &[(usize, usize)],
) -> Result<Vec<Point>> {
    let target = cell_center(layout, row, col)?;
    if is_steep(card, target) {
        return Ok(vec![card, target]);
    }
    let mut best: Option<((i32, i32), Point)> = None;
    for r in 1..=layout.field_rows_y.len() {
        for c in 1..=layout.field_columns_x.len() {
            if (r, c) == (row, col) || occupied.contains(&(r, c)) {
                continue;
            }
            let middle = cell_center(layout, r, c)?;
            if !is_steep(card, middle) {
                continue;
            }
            let distance = ((middle.x - target.x).abs(), (middle.y - target.y).abs());
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, middle));
            }
        }
    }
    Ok(match best {
        Some((_, middle)) => vec![card, middle, target],
        None => vec![card, target],
    })
}
