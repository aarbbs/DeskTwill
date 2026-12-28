//! Physical desktop coordinates. Rectangles include the top/left, exclude the bottom/right.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, right: i32, bottom: i32) -> Self {
        Self {
            x,
            y,
            right,
            bottom,
        }
    }

    pub fn between(a: Point, b: Point) -> Self {
        Self::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
    }

    pub fn width(self) -> i32 {
        self.right - self.x
    }
    pub fn height(self) -> i32 {
        self.bottom - self.y
    }
    pub fn valid(self) -> bool {
        self.x < self.right && self.y < self.bottom
    }

    pub fn contains(self, p: Point) -> bool {
        (self.x..self.right).contains(&p.x) && (self.y..self.bottom).contains(&p.y)
    }

    pub fn intersection(self, b: Self) -> Option<Self> {
        let r = Self::new(
            self.x.max(b.x),
            self.y.max(b.y),
            self.right.min(b.right),
            self.bottom.min(b.bottom),
        );
        r.valid().then_some(r)
    }

    pub fn clamp_boundary(self, p: Point) -> Point {
        Point::new(
            p.x.clamp(self.x, self.right),
            p.y.clamp(self.y, self.bottom),
        )
    }

    pub fn translated_within(self, dx: i32, dy: i32, bounds: Self) -> Self {
        let dx = dx.clamp(bounds.x - self.x, bounds.right - self.right);
        let dy = dy.clamp(bounds.y - self.y, bounds.bottom - self.bottom);
        Self::new(self.x + dx, self.y + dy, self.right + dx, self.bottom + dy)
    }

    /// The disjoint, still visible pieces after removing a foreground window.
    pub fn subtract(self, cover: Self, out: &mut Vec<Self>) {
        let Some(c) = self.intersection(cover) else {
            out.push(self);
            return;
        };
        out.extend(
            [
                Self::new(self.x, self.y, self.right, c.y),
                Self::new(self.x, c.bottom, self.right, self.bottom),
                Self::new(self.x, c.y, c.x, c.bottom),
                Self::new(c.right, c.y, self.right, c.bottom),
            ]
            .into_iter()
            .filter(|r| r.valid()),
        );
    }
}

/// GPUI uses one scale factor for the entire overlay HWND, even on a mixed-DPI desktop.
#[derive(Clone, Copy)]
pub struct Mapping {
    pub desktop: Rect,
    pub scale: f32,
}

impl Mapping {
    pub fn physical(self, x: f32, y: f32) -> Point {
        Point::new(
            self.desktop.x + (x * self.scale).round() as i32,
            self.desktop.y + (y * self.scale).round() as i32,
        )
    }

    pub fn x(self, x: i32) -> f32 {
        (x - self.desktop.x) as f32 / self.scale
    }
    pub fn y(self, y: i32) -> f32 {
        (y - self.desktop.y) as f32 / self.scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_round_trip_across_origin() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let map = Mapping {
                desktop: Rect::new(-2560, -720, 1920, 1080),
                scale,
            };
            for p in [
                Point::new(-2560, -720),
                Point::new(-1, 23),
                Point::default(),
                Point::new(1919, 1079),
            ] {
                assert_eq!(p, map.physical(map.x(p.x), map.y(p.y)));
            }
        }
    }

    #[test]
    fn shared_edges_do_not_overlap() {
        let a = Rect::new(-1280, 0, 0, 720);
        assert!(a.intersection(Rect::new(0, 0, 1920, 1080)).is_none());
        assert!(!a.contains(Point::default()));
    }
}
