//! Integer pixel coordinates shared by the tile reader and the editor.
use image::{RgbaImage, metadata::Orientation};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub(super) type Size = (u32, u32);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Transform {
    // Horizontal reflection, followed by clockwise quarter turns.
    pub(super) mirror: bool,
    pub(super) turns: u8,
}

impl Transform {
    pub(super) fn from_exif(o: Orientation) -> Self {
        use Orientation::*;
        let (mirror, turns) = match o {
            NoTransforms => (false, 0),
            Rotate90 => (false, 1),
            Rotate180 => (false, 2),
            Rotate270 => (false, 3),
            FlipHorizontal => (true, 0),
            FlipVertical => (true, 2),
            Rotate90FlipH => (true, 3),
            Rotate270FlipH => (true, 1),
        };
        Self { mirror, turns }
    }
    pub(super) fn size(self, (w, h): Size) -> Size {
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }
    pub(super) fn inverse(self, mut r: Region, size: Size) -> Region {
        let (_, mut height) = self.size(size);
        let mut width = self.size(size).0;
        for _ in 0..self.turns {
            r = Region {
                x: r.y,
                y: width - r.x - r.w,
                w: r.h,
                h: r.w,
            };
            std::mem::swap(&mut width, &mut height);
        }
        if self.mirror {
            r.x = size.0 - r.x - r.w;
        }
        r
    }
    pub(super) fn apply(self, mut buf: RgbaImage) -> RgbaImage {
        use image::imageops::*;
        if self.mirror {
            flip_horizontal_in_place(&mut buf);
        }
        match self.turns {
            1 => rotate90(&buf),
            2 => {
                rotate180_in_place(&mut buf);
                buf
            }
            3 => rotate270(&buf),
            _ => buf,
        }
    }
}
