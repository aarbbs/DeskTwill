use crate::geometry::{Point, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    New,
    Move,
    /// -1 means left/top, 0 means fixed, 1 means right/bottom.
    Resize(i32, i32),
}

#[derive(Clone, Copy)]
struct Drag {
    start: Point,
    base: Rect,
    hit: Hit,
    moved: bool,
}

pub struct Selection {
    bounds: Rect,
    pub pointer: Point,
    pub chosen: Option<Rect>,
    drag: Option<Drag>,
}

impl Selection {
    pub fn new(bounds: Rect, pointer: Point) -> Self {
        Self {
            bounds,
            pointer,
            chosen: None,
            drag: None,
        }
    }

    pub fn reset(&mut self) {
        self.chosen = None;
        self.drag = None;
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn creating(&self) -> bool {
        self.drag.is_some_and(|d| d.hit == Hit::New)
    }

    /// Deltas are in capture pixels. Resize from the exclusive right/bottom
    /// edges, keeping the top-left corner and at least one pixel.
    pub fn nudge(&mut self, dx: i32, dy: i32, resize: bool) -> bool {
        let Some(r) = self.chosen else { return false };
        if self.dragging() {
            return false;
        }
        let next = if resize {
            Rect::new(
                r.x,
                r.y,
                (r.right + dx).clamp(r.x + 1, self.bounds.right),
                (r.bottom + dy).clamp(r.y + 1, self.bounds.bottom),
            )
        } else {
            r.translated_within(dx, dy, self.bounds)
        };
        self.chosen = Some(next);
        next != r
    }

    pub fn hit(&self, p: Point, tolerance: i32) -> Hit {
        if let Some(d) = self.drag {
            return d.hit;
        }
        let Some(r) = self.chosen else {
            return Hit::New;
        };
        let side = |v: i32, a: i32, b: i32| {
            let (lo, hi) = ((v - a).abs(), (v - b).abs());
            if lo.min(hi) > tolerance {
                0
            } else if lo < hi {
                -1
            } else {
                1
            }
        };
        if p.x < r.x - tolerance
            || p.x > r.right + tolerance
            || p.y < r.y - tolerance
            || p.y > r.bottom + tolerance
        {
            return Hit::New;
        }
        match (side(p.x, r.x, r.right), side(p.y, r.y, r.bottom)) {
            (0, 0) => Hit::Move,
            (x, y) => Hit::Resize(x, y),
        }
    }

    pub fn begin(&mut self, p: Point, target: Rect, tolerance: i32) {
        self.pointer = p;
        let hit = self.hit(p, tolerance);
        if hit == Hit::New {
            self.chosen = None;
        }
        self.drag = Some(Drag {
            start: p,
            base: self.chosen.unwrap_or(target),
            hit,
            moved: false,
        });
    }

    pub fn motion(&mut self, p: Point) {
        self.pointer = p;
        let Some(d) = &mut self.drag else { return };
        let (dx, dy) = (p.x - d.start.x, p.y - d.start.y);
        if !d.moved && dx.abs().max(dy.abs()) < 2 {
            return;
        }
        d.moved = true;
        let r = d.base;
        // Win32 reports the last pixel, but the far edge of the selection is exclusive.
        let mut end = self.bounds.clamp_boundary(p);
        if end.x == self.bounds.right - 1 {
            end.x += 1;
        }
        if end.y == self.bounds.bottom - 1 {
            end.y += 1;
        }
        let rect = match d.hit {
            Hit::New => {
                let mut start = d.start;
                if start.x == self.bounds.right - 1 {
                    start.x += 1;
                }
                if start.y == self.bounds.bottom - 1 {
                    start.y += 1;
                }
                Rect::between(start, end)
            }
            Hit::Move => r.translated_within(dx, dy, self.bounds),
            Hit::Resize(x, y) => {
                let mut a = Point::new(r.x, r.y);
                let mut b = Point::new(r.right, r.bottom);
                if x < 0 {
                    a.x = end.x;
                } else if x > 0 {
                    b.x = end.x;
                }
                if y < 0 {
                    a.y = end.y;
                } else if y > 0 {
                    b.y = end.y;
                }
                Rect::between(a, b)
            }
        };
        if rect.valid() {
            self.chosen = Some(rect);
        }
    }

    /// Returns true only for a click, so Windows' double-click counter can never
    /// commit a second gesture that was actually a resize or a drag.
    pub fn release(&mut self, p: Point) -> bool {
        self.motion(p);
        if let Some(d) = self.drag.take()
            && !d.moved
        {
            self.chosen = Some(d.base);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DESK: Rect = Rect::new(-1600, -200, 1920, 1080);
    const WIN: Rect = Rect::new(-300, -80, 120, 240);

    #[test]
    fn keyboard_adjustment_stops_at_desktop_edges() {
        let mut s = Selection::new(DESK, Point::default());
        assert!(!s.nudge(1, 0, false));
        s.chosen = Some(WIN);
        assert!(s.nudge(-1, 10, false));
        assert_eq!(s.chosen, Some(Rect::new(-301, -70, 119, 250)));
        s.chosen = Some(Rect::new(1915, 1075, 1919, 1079));
        assert!(s.nudge(10, 10, false));
        assert_eq!(s.chosen, Some(Rect::new(1916, 1076, 1920, 1080)));
        assert!(!s.nudge(1, 0, true));
        assert!(s.nudge(-10, -10, true));
        assert_eq!(s.chosen, Some(Rect::new(1916, 1076, 1917, 1077)));
        s.begin(Point::new(1916, 1076), WIN, 5);
        assert!(!s.nudge(-1, 0, false));
    }

    fn drag(s: &mut Selection, a: Point, b: Point) {
        s.begin(a, WIN, 5);
        s.motion(b);
        s.release(b);
    }

    #[test]
    fn dragging_is_not_a_double_click() {
        let mut s = Selection::new(DESK, Point::default());
        s.begin(Point::default(), WIN, 5);
        assert!(s.release(Point::default()));
        s.begin(Point::default(), WIN, 5);
        s.motion(Point::new(10, 8));
        assert!(!s.release(Point::default()));
    }

    #[test]
    fn reverse_all_quadrants_and_reset() {
        let mut s = Selection::new(DESK, Point::default());
        for (x, y) in [(120, 240), (-300, 240), (120, -80), (-300, -80)] {
            drag(&mut s, Point::new(x, y), Point::new(-180 - x, 160 - y));
            assert_eq!(s.chosen, Some(WIN));
            assert!(!s.dragging());
            s.reset();
            assert_eq!(s.chosen, None);
        }
    }

    #[test]
    fn click_move_resize_through_opposite_corner() {
        let mut s = Selection::new(DESK, Point::default());
        drag(&mut s, Point::default(), Point::default());
        assert_eq!(s.chosen, Some(WIN));
        drag(&mut s, Point::new(-300, -80), Point::new(300, 400));
        assert_eq!(s.chosen, Some(Rect::new(120, 240, 300, 400)));
        drag(&mut s, Point::new(200, 300), Point::new(2048, 1400));
        assert_eq!(s.chosen, Some(Rect::new(1740, 920, 1920, 1080)));
    }

    #[test]
    fn only_a_new_drag_can_trigger_auto_crop() {
        let mut s = Selection::new(DESK, Point::default());
        s.begin(Point::default(), WIN, 5);
        assert!(s.creating());
        assert!(s.release(Point::default())); // Window click.
        for p in [Point::default(), Point::new(WIN.x, WIN.y)] {
            s.begin(p, WIN, 5);
            assert!(!s.creating());
            assert!(!s.release(Point::new(p.x + 3, p.y + 3)));
        }
        s.begin(Point::new(600, 500), WIN, 5);
        assert!(s.creating());
        assert!(!s.release(Point::new(200, 200)));
        assert!(!s.creating());
    }

    #[test]
    fn drag_to_last_pixel_in_either_direction() {
        let a = Point::new(-1600, -200);
        let b = Point::new(1919, 1079);
        for (from, to) in [(a, b), (b, a)] {
            let mut s = Selection::new(DESK, a);
            drag(&mut s, from, to);
            assert_eq!(s.chosen, Some(DESK));
        }
    }
}
