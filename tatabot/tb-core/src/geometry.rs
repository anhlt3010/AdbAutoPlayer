#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BoxRegion {
    pub top_left: Point,
    pub width: i32,
    pub height: i32,
}

impl BoxRegion {
    pub const fn new(top_left: Point, width: i32, height: i32) -> Self {
        Self {
            top_left,
            width,
            height,
        }
    }

    pub const fn center(&self) -> Point {
        Point::new(
            self.top_left.x + self.width / 2,
            self.top_left.y + self.height / 2,
        )
    }

    pub const fn bottom_right(&self) -> Point {
        Point::new(self.top_left.x + self.width, self.top_left.y + self.height)
    }
}
