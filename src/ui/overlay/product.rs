//! Review before publishing. A cancelled dialog leaves the result available.
use super::*;
use crate::{ocr, output, video::Recording};
use anyhow::{Result, ensure};

pub(super) enum Product {
    Video(Recording),
    Text(Box<Editor>),
}

#[derive(Default)]
pub(super) struct TextViewport {
    pub(super) rect: Option<Rect>,
    rendered: Option<(u64, u32, Point)>,
    line_height: i32,
    limit: Point,
    // Keep fractional physical pixels between high-resolution wheel events.
    offset: gpui::Point<f32>,
}

impl TextViewport {
    fn origin(&self, r: Rect) -> Point {
        Point::new(
            r.x - self.offset.x.round() as i32,
            r.y - self.offset.y.round() as i32,
        )
    }

    fn update(&mut self, r: Rect, layout: &Layout, cursor: usize) {
        self.line_height = layout.height;
        self.limit = Point::new(
            (layout.bounds.width() - r.width()).max(0),
            (layout.bounds.height() - r.height()).max(0),
        );
        // Reveal the caret minimally on edits. A wheel event alone must never
        // pull the viewport back to the insertion point.
        let reveal = |offset: f32, pos: i32, space: i32, limit: i32| {
            offset
                .clamp((pos - space.max(0)) as f32, pos as f32)
                .clamp(0., limit as f32)
        };
        let c = layout.caret(cursor);
        self.offset.x = reveal(self.offset.x, c.x, r.width() - 2, self.limit.x);
        self.offset.y = reveal(self.offset.y, c.y, r.height() - layout.height, self.limit.y);
    }

    fn scroll(&mut self, delta: gpui::ScrollDelta, scale: f32) -> bool {
        let delta = delta.pixel_delta(px(self.line_height as f32 / scale));
        let mut x = f32::from(delta.x) * scale;
        let y = f32::from(delta.y) * scale;
        // A single wide line is also browsable with a vertical mouse wheel.
        if self.limit.y == 0 && x == 0. {
            x = y;
        }
        let before = self.offset;
        self.offset.x = (before.x - x).clamp(0., self.limit.x as f32);
        self.offset.y = (before.y - y).clamp(0., self.limit.y as f32);
        self.offset != before
    }
}

impl Overlay {
    pub(super) fn set_product(&mut self, p: Product) {
        self.discard = false;
        self.product = Some(p);
        self.review = Default::default();
        self.ocr_view = Default::default();
        self.error = None;
    }
    pub(super) fn start_ocr(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.selection.chosen else {
            return;
        };
        if self.busy || self.editor.composing() {
            return;
        }
        let b = match self.snap.bitmap.crop(&self.snap.scene, r) {
            Ok(b) => b,
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        self.busy = true;
        let revision = self.editor.revision;
        let ticket = self.ocr_ticket;
        self.error = None;
        let language = self.language;
        if let Some(old) = self.original.take() {
            let _ = w.drop_image(old);
        }
        self.original = Some(render_bitmap(b.clone()));
        let scale = w.scale_factor();
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { ocr::recognize(b, language) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if ticket != this.ocr_ticket {
                    return;
                }
                this.busy = false;
                match result {
                    Ok(value) => {
                        if matches!(this.product, Some(Product::Text(_))) {
                            if this.editor.revision != revision {
                                this.error = Some("编辑内容已变更，已保留现有文字".into());
                            } else {
                                this.ocr_tag = value.tag;
                                let text = this.editor.text_mut().unwrap();
                                text.select(0..text.value().len());
                                text.replace(None, &value.text, false, None);
                                text.move_to(0, false);
                            }
                            cx.notify();
                            return;
                        }
                        let previous = std::mem::take(&mut this.editor);
                        this.editor.tool = Tool::Text;
                        this.editor.settings.font = 17;
                        this.editor.settings.color = palette(cx).text;
                        this.editor.begin(Point::default(), scale);
                        let text = this.editor.text_mut().unwrap();
                        this.ocr_tag = value.tag;
                        this.copied = false;
                        text.replace(None, &value.text, false, None);
                        text.finish();
                        text.move_to(0, false);
                        this.set_product(Product::Text(Box::new(previous)));
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.review.stop();
        if matches!(self.product, Some(Product::Video(_))) && !self.discard {
            self.discard = true;
            self.error = Some("再次确认将删除这段未保存的视频，也可直接保存".into());
            cx.notify();
            return;
        }
        self.discard = false;
        self.review = Default::default();
        if let Some(Product::Text(previous)) = self.product.take() {
            self.editor = *previous;
        }
        if let Some(old) = self.product_image.take() {
            let _ = w.drop_image(old);
        }
        if let Some(old) = self.original.take() {
            let _ = w.drop_image(old);
        }
        self.ocr_view = Default::default();
        self.error = None;
        self.selecting_text = false;
        cx.notify();
    }
    pub(super) fn publish_product(
        &mut self,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.discard = false;
        self.error = None;
        self.review.stop();
        let h = native::hwnd(w);
        let Some(p) = &self.product else { return };
        if self.closing || self.busy || self.editor.composing() {
            return;
        }
        #[cfg(all(test, feature = "visual-tests"))]
        w.render_to_image()
            .unwrap()
            .save(match p {
                Product::Text(_) => ".local/previews/ocr.png",
                Product::Video(_) => ".local/previews/video-review.png",
            })
            .unwrap();
        let result = (|| -> Result<Option<&'static str>> {
            match p {
                Product::Video(rec) => {
                    #[cfg(all(test, feature = "visual-tests"))]
                    {
                        rec.save(".local/previews/demo-mic.mp4".as_ref())?;
                        println!(
                            "Video with test silence: {} frames, audio={}",
                            rec.frames, rec.audio
                        );
                    }
                    if action != Action::Save {
                        return Ok(None);
                    }
                    let Some(path) = output::choose_path(h, true)? else {
                        return Ok(None);
                    };
                    rec.save(&path)?;
                    Ok(Some("录屏已保存为 MP4"))
                }
                Product::Text(_) => {
                    if action != Action::Copy {
                        return Ok(None);
                    }
                    let text = self.editor.writing().unwrap().0.value();
                    ensure!(!text.trim().is_empty(), "识别结果为空");
                    #[cfg(not(test))]
                    output::copy_text(h, text)?;
                    #[cfg(test)]
                    super::super::smoke::accept_text(output::unicode_bytes(text));
                    Ok(Some("已复制文字"))
                }
            }
        })();
        match result {
            Ok(Some(status)) => {
                if matches!(self.product, Some(Product::Text(_))) {
                    self.copied = true;
                    self.error = None;

                    self.closing = true;
                    cx.notify();
                    cx.spawn_in(w, async move |view, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(680))
                            .await;
                        let _ = view.update_in(cx, |this, w, _| {
                            let _ = this.done.try_send(Finish::Message(status));
                            w.remove_window();
                        });
                    })
                    .detach();
                    return;
                }
                self.closing = true;
                let _ = self.done.try_send(Finish::Message(status));
                w.remove_window();
            }
            Ok(None) => {}
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    fn text_image(&mut self, r: Rect, p: &Palette) -> Result<Bitmap> {
        let (b, _, px) = self.editor.writing().unwrap();
        let view = &mut self.ocr_view;
        if view.rect != Some(r)
            || view
                .rendered
                .is_none_or(|(rev, ..)| rev != self.editor.revision)
        {
            let layout = Layout::new(Point::default(), b.value(), px)?;
            view.update(r, &layout, b.cursor());
        }
        let origin = view.origin(r);
        let mut image = Bitmap {
            width: r.width() as u32,
            height: r.height() as u32,
            bytes: bgra(p.panel).repeat(r.width() as usize * r.height() as usize),
        };
        annotation::sample_text(&mut image, r, origin, b.value(), px, p.text)?;
        self.editor.set_text_origin(origin);
        view.rect = Some(r);
        view.rendered = Some((self.editor.revision, p.text, origin));
        Ok(image)
    }
    pub(super) fn render_product(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let m = self.map(w);
        let monitor = self.snap.scene.monitor(self.anchor);
        let title = format!("提取文字   ·   {}", self.ocr_tag);
        let width = (monitor.width() as f32 / m.scale - 28.).min(720.);
        let height = (monitor.height() as f32 / m.scale - 28.).min(560.);
        let x = m.x(monitor.x) + (monitor.width() as f32 / m.scale - width) / 2.;
        let y = m.y(monitor.y) + (monitor.height() as f32 / m.scale - height) / 2.;
        let source_h = (height * 0.35).min(196.);
        let r = Rect::between(
            m.physical(x + 24., y + 66. + source_h),
            m.physical(x + width - 22., y + height - 78.),
        );
        // The OCR editor is a rasterized UI element, unlike the source image above it.
        let revision = (self.editor.revision, p.text, self.ocr_view.origin(r));
        if self.ocr_view.rect != Some(r) || self.ocr_view.rendered != Some(revision) {
            if let Some(old) = self.product_image.take() {
                let _ = w.drop_image(old);
            }
            match self.text_image(r, p) {
                Ok(b) => self.product_image = Some(render_bitmap(b)),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        let can_copy = !self.busy
            && !self.editor.composing()
            && self
                .editor
                .writing()
                .is_some_and(|(text, _, _)| !text.value().trim().is_empty());
        let button = |label: &'static str, action: Action| {
            let cancel = action == Action::Cancel;
            div()
                .id(label)
                .h(px(35.))
                .px(px(15.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .text_size(px(14.))
                .button(if cancel {
                    p.secondary
                } else if can_copy {
                    p.primary
                } else {
                    p.disabled
                })
                .when(cancel || can_copy, |s| {
                    s.on_click(cx.listener(move |this, _, w, cx| {
                        if action == Action::Cancel {
                            if this.busy {
                                this.command(Action::Cancel, w, cx);
                                return;
                            }
                            this.back(w, cx);
                            this.selection.reset();
                        } else {
                            this.publish_product(action, w, cx)
                        }
                    }))
                })
                .child(label)
        };
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(p.base))
            .track_focus(&self.focus)
            .font(ui_font())
            .text_size(px(14.))
            .line_height(px(21.))
            .on_key_down(cx.listener(Self::key))
            .child(
                img(self.image.clone())
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            .child(div().absolute().size_full().bg(rgba(0x081d2aba)))
            .child(
                at(x, y, width, height)
                    .bg(rgb(p.panel))
                    .rounded(px(16.))
                    .shadow_lg(),
            )
            .child(
                at(x + 22., y + 12., width - 44., 36.)
                    .text_color(rgb(p.text))
                    .flex()
                    .items_center()
                    .text_size(px(17.))
                    .line_height(px(25.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                at(
                    x + 15.,
                    y + 54. + source_h,
                    width - 30.,
                    height - 124. - source_h,
                )
                .rounded(px(7.))
                .border_1()
                .border_color(rgb(p.line))
                .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, w, cx| {
                    if !this.closing && this.ocr_view.scroll(e.delta, w.scale_factor()) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .bg(rgb(p.panel)),
            );
        if let Some(image) = &self.product_image {
            root = root.child(
                img(image.clone())
                    .absolute()
                    .left(px(m.x(r.x)))
                    .top(px(m.y(r.y)))
                    .w(px(r.width() as f32 / m.scale))
                    .h(px(r.height() as f32 / m.scale))
                    .object_fit(ObjectFit::Contain),
            );
        }
        {
            if let Some(original) = &self.original {
                root = root.child(
                    at(x + 15., y + 54., width - 30., source_h - 10.)
                        .bg(rgb(p.stage))
                        .rounded(px(9.))
                        .overflow_hidden()
                        .child(
                            img(original.clone())
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                );
            }
            let chip = |label: &'static str| {
                div()
                    .id(label)
                    .rounded(px(7.))
                    .px(px(11.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .button(if self.busy { p.disabled } else { p.secondary })
                    .child(label)
            };
            root = root.child(
                at(x + width - 197., y + 14., 182., 32.)
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        chip(self.language.label()).on_click(cx.listener(|this, _, _, cx| {
                            if !this.busy {
                                this.language = this.language.next();
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        chip(if self.busy { "识别中" } else { "重试" })
                            .on_click(cx.listener(|this, _, w, cx| this.start_ocr(w, cx))),
                    ),
            );
            if width > 478. {
                root = root.child(
                    at(x + 22., y + height - 55., 244., 38.)
                        .text_size(px(14.))
                        .text_color(rgb(p.muted))
                        .flex()
                        .items_center()
                        .child("对照原图编辑，Ctrl + Z 撤销"),
                );
            }
            if self.copied {
                return root.child(
                    at(x + 18., y + height - 58., width - 36., 42.)
                        .rounded(px(8.))
                        .bg(rgb(p.success_bg))
                        .text_color(rgb(p.success))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child("已复制到剪贴板"),
                );
            }
            root = self
                .text_overlay(root, r, m, cx)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        let p = this.point(w, e.position);
                        if r.contains(p)
                            && !this.editor.composing()
                            && let Some(l) = this.layout()
                        {
                            this.editor
                                .text_mut()
                                .unwrap()
                                .move_to(l.index(p), e.modifiers.shift);
                            this.selecting_text = true;
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_move(cx.listener(Self::motion))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.selecting_text = false),
                );
        }
        if let Some(error) = &self.error {
            root = root.child(
                at(x + 15., y + height - 102., width - 30., 32.)
                    .bg(rgb(p.error_bg))
                    .rounded(px(8.))
                    .text_color(rgb(p.error))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(14.))
                    .child(error.clone()),
            );
        }
        root.child(
            at(x + 15., y + height - 56., width - 30., 40.)
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(button("重选", Action::Cancel))
                .child(button("复制文字", Action::Copy)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ScrollDelta, point};

    #[test]
    fn wheel_scrolls_without_moving_the_caret_and_clicks_use_the_visible_row() {
        let body = "首行\n第二行\n第三行\n末行";
        let layout = Layout::new(Point::default(), body, 17).unwrap();
        let h = layout.height;
        let r = Rect::new(-400, 100, -150, 100 + 2 * h + 5);
        let mut view = TextViewport::default();
        view.update(r, &layout, 0);
        let lines = |n| ScrollDelta::Lines(point(0., n));
        assert!(!view.scroll(lines(1.), 1.5));
        assert!(view.scroll(lines(-1.), 1.5));
        assert_eq!(view.origin(r), Point::new(r.x, r.y - h));
        let visible = Layout::new(view.origin(r), body, 17).unwrap();
        let click = visible.index(Point::new(r.x, r.y + 1));
        assert_eq!(click, "首行\n".len());
        view.update(r, &layout, click);
        assert_eq!(view.origin(r), Point::new(r.x, r.y - h));
        assert!(view.scroll(lines(-100.), 1.5));
        assert_eq!(view.origin(r).y + layout.bounds.height(), r.bottom);
        assert!(!view.scroll(lines(-1.), 1.5));
        view.update(r, &layout, 0);
        assert_eq!(view.origin(r).y, r.y);
        view.update(r, &layout, body.len());
        assert_eq!(view.origin(r).y + layout.bounds.height(), r.bottom);
    }

    #[test]
    fn wheel_accumulates_pixels_and_resets_when_text_fits() {
        let r = Rect::new(30, 20, 140, 100);
        let mut view = TextViewport::default();
        let layout = Layout::new(Point::default(), &"宽".repeat(50), 17).unwrap();
        view.update(r, &layout, 0);
        for _ in 0..4 {
            view.scroll(ScrollDelta::Pixels(point(px(0.), px(-0.125))), 2.);
        }
        assert_eq!(view.origin(r), Point::new(r.x - 1, r.y));
        assert!(view.scroll(ScrollDelta::Lines(point(-100., 0.)), 2.));
        assert_eq!(view.origin(r).x + layout.bounds.width(), r.right);
        view.update(r, &Layout::new(Point::default(), "短", 17).unwrap(), 0);
        assert_eq!(view.origin(r), Point::new(r.x, r.y));
        assert!(!view.scroll(ScrollDelta::Lines(point(-1., -1.)), 2.));
    }
}
