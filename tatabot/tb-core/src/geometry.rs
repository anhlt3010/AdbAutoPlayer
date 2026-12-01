//! Screen geometry (pixels, origin at the top-left corner).

/// A pixel position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Point {
    /// Column.
    pub x: i32,
    /// Row.
    pub y: i32,
}

impl Point {
    /// Creates a point.
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// An axis-aligned rectangle (the Python bot's `Box`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BoxRegion {
    /// Top-left corner.
    pub top_left: Point,
    /// Width in pixels.
    pub width: i32,
    /// Height in pixels.
    pub height: i32,
}

impl BoxRegion {
    /// Creates a region.
    pub const fn new(top_left: Point, width: i32, height: i32) -> Self {
        Self {
            top_left,
            width,
            height,
        }
    }

    /// Centre, rounded down as the Python `Box.center` (integer division).
    pub const fn center(&self) -> Point {
        Point::new(
            self.top_left.x + self.width / 2,
            self.top_left.y + self.height / 2,
        )
    }

    /// The exclusive bottom-right corner (`top_left + size`).
    pub const fn bottom_right(&self) -> Point {
        Point::new(self.top_left.x + self.width, self.top_left.y + self.height)
    }
}
