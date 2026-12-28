//! Keep native glyph positions and UTF-8 indices. Only tabs require extra advance.
use super::LINE;
use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, HighlightStyle,
    InspectorElementId, LayoutId, LineLayout, Pixels, Point, SharedString, Size, Style, TextAlign,
    TextRun, Window, WrapBoundary, WrappedLine, WrappedLineLayout, point, px, relative, size,
};
use icu_segmenter::LineSegmenter;
use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

const EDGE: f32 = 1.;

fn row_start(line: &WrappedLine, row: usize) -> Option<&gpui::ShapedGlyph> {
    let wrap = line.wrap_boundaries.get(row.checked_sub(1)?)?;
    Some(&line.runs()[wrap.run_ix].glyphs[wrap.glyph_ix])
}

fn nearest_stop(line: &WrappedLine, pos: Point<Pixels>) -> usize {
    let mut i = match line.index_for_position(pos, px(LINE)) {
        Ok(i) => i,
        Err(edge) => return edge,
    };
    // A fallback glyph (for instance an accent) isn't a separate caret stop.
    let mut cursor = GraphemeCursor::new(i, line.len(), true);
    if cursor.is_boundary(&line.text, 0) == Ok(false) {
        i = cursor
            .prev_boundary(&line.text, 0)
            .ok()
            .flatten()
            .unwrap_or(i);
    }
    let Some(cluster) = line.text[i..].graphemes(true).next() else {
        return i;
    };
    let end = i + cluster.len();
    // Compare both sides in the unwrapped coordinate space, including the
    // last glyph on one row and the first glyph on the next.
    let left = row_start(line, (pos.y / px(LINE)) as usize).map_or(px(0.), |g| g.position.x);
    let glyphs = &line.unwrapped_layout;
    if left + pos.x > (glyphs.x_for_index(i) + glyphs.x_for_index(end)) / 2. {
        end
    } else {
        i
    }
}

fn layout_line(line: &mut WrappedLine, width: Pixels) {
    let source = &line.unwrapped_layout;
    // Keep GPUI's native visual order and wrapping for bidirectional text.
    if line.text.is_empty()
        || !source
            .runs
            .iter()
            .flat_map(|r| r.glyphs.iter().map(|g| g.index))
            .is_sorted()
    {
        return;
    }

    let unwrapped_layout = if line.text.contains('\t') {
        let mut offset = px(0.);
        let mut runs = source.runs.clone();
        let mut tabs = line.text.match_indices('\t').map(|(i, _)| i).peekable();
        for run in &mut runs {
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for glyph in &mut glyphs {
                while tabs.next_if(|i| *i < glyph.index).is_some() {
                    offset += source.font_size;
                }
                glyph.position.x += offset;
            }
            run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        offset += source.font_size * tabs.count();
        Arc::new(LineLayout {
            runs,
            width: source.width + offset,
            ..**source
        })
    } else {
        if source.width <= width {
            return;
        }
        source.clone()
    };
    let mut wrapped = WrappedLineLayout {
        unwrapped_layout,
        wrap_width: Some(width),
        ..Default::default()
    };
    if wrapped.unwrapped_layout.width > width {
        wrap(&line.text, &mut wrapped, width);
    }
    **line = Arc::new(wrapped);
}

// Use GPUI's ICU line breaking rules with the adjusted advances. Never break
// inside a composed character, even for a long word with no legal breaks.
fn wrap(text: &str, line: &mut WrappedLineLayout, width: Pixels) {
    let mut breaks = LineSegmenter::new_for_non_complex_scripts(Default::default())
        .segment_str(text)
        .peekable();
    let mut clusters = text.grapheme_indices(true).peekable();
    let layout = &line.unwrapped_layout;
    let mut glyphs = layout
        .runs
        .iter()
        .enumerate()
        .flat_map(|(run_ix, run)| {
            run.glyphs.iter().enumerate().map(move |(glyph_ix, g)| {
                (WrapBoundary { run_ix, glyph_ix }, g.index, g.position.x)
            })
        })
        .filter(|(_, i, _)| {
            let mut start = false;
            while clusters.next_if(|(offset, _)| offset <= i).is_some() {
                start = true;
            }
            start
        })
        .peekable();
    let mut left = px(0.);
    let mut candidate = None;
    while let Some((at, index, x)) = glyphs.next() {
        while breaks.next_if(|&i| i < index).is_some() {}
        if breaks.next_if_eq(&index).is_some() && x > left {
            candidate = Some((at, x));
        }
        let right = glyphs.peek().map_or(layout.width, |g| g.2);
        if right - left > width && x > left {
            let (boundary, start) = candidate.take().unwrap_or((at, x));
            line.wrap_boundaries.push(boundary);
            left = start;
            if right - left > width && x > left {
                line.wrap_boundaries.push(at);
                left = x;
            }
        }
    }
}

#[derive(PartialEq)]
struct Content {
    text: SharedString,
    runs: Vec<TextRun>,
    font_size: Pixels,
    scale: f32,
}

#[derive(Default)]
struct Measured {
    content: Option<Rc<Content>>,
    lines: Vec<WrappedLine>,
    size: Size<Pixels>,
    origin: Point<Pixels>,
}

#[derive(Clone, Default)]
pub(in crate::ui) struct FieldLayout(Rc<RefCell<Measured>>);

impl FieldLayout {
    pub(in crate::ui) fn element(
        &self,
        text: &str,
        highlight: Option<(Range<usize>, HighlightStyle)>,
    ) -> impl Element + use<> {
        FieldText {
            text: SharedString::new(text),
            highlight,
            layout: self.clone(),
        }
    }

    // Reuse the measurement for scrolling, caret blinks and focus changes.
    fn measure(&self, content: &Rc<Content>, width: Pixels, w: &Window) -> Size<Pixels> {
        let mut state = self.0.borrow_mut();
        if state.size.width == width && state.content.as_ref() == Some(content) {
            return state.size;
        }
        let inner = (width - px(EDGE * 2.)).max(px(1.));
        // Shape a tab as a blank glyph so a font without a Tab glyph cannot
        // display a missing-character box. Both are one byte in UTF-8.
        let tabs = content.text.contains('\t');
        let display = if tabs {
            SharedString::from(content.text.replace('\t', " "))
        } else {
            content.text.clone()
        };
        let mut lines = w
            .text_system()
            .shape_text(display, content.font_size, &content.runs, Some(inner), None)
            .unwrap_or_default()
            .into_vec();
        if tabs {
            for (line, text) in lines.iter_mut().zip(content.text.split('\n')) {
                if text.contains('\t') && text.len() == line.text.len() {
                    line.text = SharedString::new(text);
                }
            }
        }
        let mut height = px(0.);
        for line in &mut lines {
            layout_line(line, inner);
            height += line.size(px(LINE)).height;
        }
        state.lines = lines;
        state.size = size(width, height);
        state.content = Some(content.clone());
        state.size
    }

    pub(in crate::ui) fn position_for_index(&self, mut i: usize) -> Option<Point<Pixels>> {
        let state = self.0.borrow();
        let mut origin = state.origin;
        for line in &state.lines {
            if i <= line.len() {
                let pos = line.position_for_index(i, px(LINE))?;
                // An insertion point at a wrap belongs to the new row.
                let next = (pos.y / px(LINE)) as usize + 1;
                if row_start(line, next).is_some_and(|g| g.index == i) {
                    return Some(origin + point(px(0.), px(LINE) * next));
                }
                return Some(origin + pos);
            }
            origin.y += line.size(px(LINE)).height;
            i -= line.len() + 1;
        }
        None
    }

    pub(in crate::ui) fn index_for_position(&self, p: Point<Pixels>) -> usize {
        let state = self.0.borrow();
        let mut pos = p - state.origin;
        if pos.y < px(0.) {
            return 0;
        }
        let mut start = 0;
        for line in &state.lines {
            let height = line.size(px(LINE)).height;
            if pos.y < height {
                return start + nearest_stop(line, pos);
            }
            start += line.len() + 1;
            pos.y -= height;
        }
        start.saturating_sub(1)
    }
}

struct FieldText {
    text: SharedString,
    highlight: Option<(Range<usize>, HighlightStyle)>,
    layout: FieldLayout,
}

impl Element for FieldText {
    type RequestLayoutState = Rc<Content>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = w.text_style();
        let runs = if let Some((r, h)) = self.highlight.take() {
            vec![
                style.to_run(r.start),
                style.clone().highlight(h).to_run(r.len()),
                style.to_run(self.text.len() - r.end),
            ]
        } else {
            vec![style.to_run(self.text.len())]
        };
        let content = Rc::new(Content {
            text: self.text.clone(),
            runs,
            font_size: style.font_size.to_pixels(w.rem_size()),
            scale: w.scale_factor(),
        });
        let layout = self.layout.clone();
        let input = content.clone();
        let mut block = Style::default();
        block.size.width = relative(1.).into();
        let id = w.request_measured_layout(block, move |known, available, w, _| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                _ => Pixels::MAX,
            });
            layout.measure(&input, width, w)
        });
        (id, content)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        input: &mut Self::RequestLayoutState,
        w: &mut Window,
        _: &mut App,
    ) {
        self.layout.measure(input, bounds.size.width, w);
        self.layout.0.borrow_mut().origin = bounds.origin + point(px(EDGE), px(0.));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        let state = self.layout.0.borrow();
        let mut origin = state.origin;
        let clip = w.content_mask().bounds;
        for line in &state.lines {
            if origin.y >= clip.bottom() {
                break;
            }
            let height = line.size(px(LINE)).height;
            if origin.y + height > clip.top() {
                let _ = line.paint_background(origin, px(LINE), TextAlign::Left, None, w, cx);
                let _ = line.paint(origin, px(LINE), TextAlign::Left, None, w, cx);
            }
            origin.y += height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{FontId, GlyphId, ShapedGlyph, ShapedRun};

    #[test]
    fn tab_advances_without_extra_caret_stops() {
        let mut line = WrappedLine::default();
        line.text = "A\tB".into();
        let glyphs = [(0, 0.), (1, 10.), (2, 14.)]
            .into_iter()
            .map(|(index, x)| ShapedGlyph {
                id: GlyphId(1),
                index,
                position: point(px(x), px(0.)),
                is_emoji: false,
            })
            .collect();
        *line = Arc::new(WrappedLineLayout {
            unwrapped_layout: Arc::new(LineLayout {
                runs: vec![ShapedRun {
                    font_id: FontId(0),
                    glyphs,
                }],
                font_size: px(15.),
                width: px(24.),
                len: 3,
                ..Default::default()
            }),
            ..Default::default()
        });
        layout_line(&mut line, px(200.));
        let stops = &line.runs()[0].glyphs;
        assert_eq!(stops[2].index, 2);
        assert_eq!(stops[2].position.x - stops[1].position.x, px(19.));
    }

    #[test]
    fn native_spacing_keeps_combining_marks_and_reflows_whole_clusters() {
        let mut line = WrappedLine::default();
        line.text = "中e\u{301}文".into();
        let glyphs = [(0, 0.), (3, 15.), (4, 19.), (6, 23.)]
            .into_iter()
            .map(|(index, x)| ShapedGlyph {
                id: GlyphId(1),
                index,
                position: point(px(x), px(0.)),
                is_emoji: false,
            })
            .collect();
        *line = Arc::new(WrappedLineLayout {
            unwrapped_layout: Arc::new(LineLayout {
                runs: vec![ShapedRun {
                    font_id: FontId(0),
                    glyphs,
                }],
                font_size: px(15.),
                width: px(38.),
                len: line.text.len(),
                ..Default::default()
            }),
            ..Default::default()
        });
        layout_line(&mut line, px(22.));
        let glyphs = &line.runs()[0].glyphs;
        assert_eq!(glyphs[1].position.x, px(15.));
        assert_eq!(glyphs[2].position.x, px(19.));
        assert_eq!(glyphs[3].position.x, px(23.));
        assert_eq!(line.unwrapped_layout.width, px(38.));
        assert_eq!(nearest_stop(&line, point(px(3.), px(30.))), 3);
        assert_eq!(nearest_stop(&line, point(px(6.), px(30.))), 6);
        assert_eq!(
            line.wrap_boundaries
                .iter()
                .map(|b| b.glyph_ix)
                .collect::<Vec<_>>(),
            [1, 3]
        );
        let layout = FieldLayout::default();
        layout.0.borrow_mut().lines.push(line);
        for (i, row) in [(0, 0), (3, 1), (6, 2)] {
            let p = layout.position_for_index(i).unwrap();
            assert_eq!(p, point(px(0.), px(LINE) * row));
            assert_eq!(layout.index_for_position(p), i);
        }
    }
}
