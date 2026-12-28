//! Annotation coordinates always refer to physical pixels on the frozen desktop.
mod compose;
pub mod text;
mod typography;
pub(crate) use typography::draw as sample_text;

pub use compose::{compose, patch, preview_bounds};
pub use typography::Layout;

use crate::geometry::{Point, Rect};
use std::hash::RandomState;
use text::Buffer;

pub const PALETTE: [u32; 7] = [
    0xed404d, 0xff9b21, 0x12a67b, 0x2e76eb, 0x854ade, 0x172737, 0xffffff,
];
pub const STROKES: [i32; 3] = [2, 4, 7];
pub const FONT_SIZES: [i32; 4] = [16, 22, 30, 42];
pub const BLOCKS: [i32; 4] = [6, 12, 20, 32];

#[derive(Default, Copy, Clone, Debug, PartialEq, Eq)]
pub enum MosaicMode {
    #[default]
    Secure,
    Solid,
    Classic,
}

#[derive(Default, Copy, Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Rectangle,
    Arrow,
    Text,
    Pen,
    Mosaic,
}

#[derive(Copy, Clone)]
pub struct Options {
    pub color: u32,
    pub width: i32,
    pub font: i32,
    pub block: i32,
    pub mosaic: MosaicMode,
    pub solid_color: u32,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            color: PALETTE[0],
            width: 4,
            font: 22,
            block: 12,
            mosaic: MosaicMode::default(),
            solid_color: PALETTE[5],
        }
    }
}
impl Options {
    fn scaled(self, scale: f32) -> Self {
        let px = |v: i32| (v as f32 * scale).round().max(1.) as i32;
        Self {
            width: px(self.width),
            font: px(self.font),
            block: px(self.block),
            ..self
        }
    }
}

enum Shape {
    Rectangle(Point, Point),
    Arrow(Point, Point),
    Pen(Vec<Point>),
    Mosaic(Point, Point, RandomState),
    Text(Point, Box<Buffer>),
}

struct Mark {
    shape: Shape,
    style: Options,
}

impl Mark {
    fn valid(&self) -> bool {
        match &self.shape {
            Shape::Rectangle(a, b) | Shape::Mosaic(a, b, _) => Rect::between(*a, *b).valid(),
            Shape::Arrow(a, b) => a != b,
            Shape::Pen(points) => !points.is_empty(),
            Shape::Text(_, t) => !t.value().trim().is_empty(),
        }
    }
}

#[derive(Default)]
pub struct Editor {
    pub tool: Tool,
    pub settings: Options,
    done: Vec<Mark>,
    undone: Vec<Mark>,
    draft: Option<Mark>,
    pub revision: u64,
}

impl Editor {
    pub fn begin(&mut self, p: Point, scale: f32) {
        let shape = match self.tool {
            Tool::Select => return,
            Tool::Rectangle => Shape::Rectangle(p, p),
            Tool::Arrow => Shape::Arrow(p, p),
            Tool::Mosaic => Shape::Mosaic(p, p, RandomState::new()),
            Tool::Pen => Shape::Pen(vec![p]),
            Tool::Text => Shape::Text(p, Box::default()),
        };
        self.draft = Some(Mark {
            shape,
            style: self.settings.scaled(scale),
        });
        self.revision += 1;
    }
    pub fn dragging(&self) -> bool {
        self.draft.is_some() && self.writing().is_none()
    }
    pub fn mosaic_draft(&self, selection: Rect) -> Option<Rect> {
        match self.draft.as_ref()?.shape {
            Shape::Mosaic(a, b, _) => Rect::between(a, b).intersection(selection),
            _ => None,
        }
    }
    pub fn writing(&self) -> Option<(&Buffer, Point, i32)> {
        let d = self.draft.as_ref()?;
        if let Shape::Text(at, b) = &d.shape {
            Some((b, *at, d.style.font))
        } else {
            None
        }
    }
    pub fn composing(&self) -> bool {
        self.writing().is_some_and(|(t, _, _)| t.marked.is_some())
    }

    pub fn text_mut(&mut self) -> Option<&mut Buffer> {
        if let Shape::Text(_, b) = &mut self.draft.as_mut()?.shape {
            self.revision += 1;
            Some(b)
        } else {
            None
        }
    }
    pub fn set_text_origin(&mut self, p: Point) {
        if let Some(Mark {
            shape: Shape::Text(origin, _),
            ..
        }) = &mut self.draft
        {
            *origin = p;
        }
    }

    pub fn update_style(&mut self, scale: f32) {
        if let Some(d) = &mut self.draft {
            d.style = self.settings.scaled(scale);
            self.revision += 1;
        }
    }
    pub fn extend(&mut self, p: Point) {
        if let Some(d) = &mut self.draft {
            match &mut d.shape {
                Shape::Arrow(_, end) | Shape::Rectangle(_, end) | Shape::Mosaic(_, end, _) => {
                    *end = p
                }
                Shape::Pen(points) if points.last() != Some(&p) => points.push(p),
                _ => return,
            }
            self.revision += 1;
        }
    }

    /// A press/release pair or one completed text block adds exactly one entry.
    pub fn finish(&mut self) {
        if let Some(mut d) = self.draft.take() {
            if d.valid() {
                if let Shape::Text(_, b) = &mut d.shape {
                    b.finish();
                }
                self.done.push(d);
                self.undone.clear();
            }
            self.revision += 1;
        }
    }
    pub fn cancel_draft(&mut self) -> bool {
        if self.draft.take().is_some() {
            self.revision += 1;
            true
        } else {
            false
        }
    }
    pub fn has_marks(&self) -> bool {
        !self.done.is_empty() || self.draft.is_some()
    }
    pub fn can_history(&self, redo: bool) -> bool {
        if let Some((b, _, _)) = self.writing() {
            return b.can_history(redo);
        }
        !self.dragging() && !(if redo { &self.undone } else { &self.done }).is_empty()
    }
    pub fn history(&mut self, redo: bool) {
        if !self.can_history(redo) {
            return;
        }
        if let Some(b) = self.text_mut() {
            b.history(redo);
            return;
        }
        let (from, to) = if redo {
            (&mut self.undone, &mut self.done)
        } else {
            (&mut self.done, &mut self.undone)
        };
        if let Some(mark) = from.pop() {
            to.push(mark);
            self.revision += 1;
        }
    }
    fn marks(&self) -> impl Iterator<Item = &Mark> + Clone {
        self.done
            .iter()
            .chain(&self.draft)
            .filter(|mark| mark.valid())
    }
}

#[cfg(test)]
mod tests;
