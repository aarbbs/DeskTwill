//! Review before publishing. A cancelled dialog leaves the result available.
use super::*;
use crate::{ocr, output, video::Recording};
use anyhow::{Result, ensure};

use super::super::text_field::{Field, Kind};

pub(super) enum Product {
    Video(Recording),
    Text(Box<Field>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Exit {
    Back,
    Close,
}

// Use explicit dimensions. Intrinsic image size can otherwise expand a GPUI flex item
// past its clipping container before ObjectFit is applied.
fn fit(source: (f32, f32), space: (f32, f32)) -> (f32, f32) {
    let scale = (space.0 / source.0).min(space.1 / source.1);
    (source.0 * scale, source.1 * scale)
}

impl Overlay {
    pub(super) fn close_button(&self, side: f32, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let p = palette(cx);
        div()
            .id("close-overlay")
            .aria_label("关闭")
            .size(px(side))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .button(p.dismiss)
            .tooltip(|_, cx| cx.new(|_| Tip("关闭")).into())
            .child(icon(Icon::Close, 18., p.dismiss.fg))
            .on_click(cx.listener(|this, _, w, cx| this.leave(Exit::Close, w, cx)))
    }

    pub(super) fn set_product(&mut self, p: Product) {
        self.discard = None;
        self.product = Some(p);
        self.review = Default::default();
        self.expanded = false;
        self.error = None;
    }
    pub(super) fn start_ocr(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.selection.chosen else {
            return;
        };
        if self.busy || self.composing() || self.closing {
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
        let previous = self.ocr_field().map(|d| d.buffer.value().to_owned());
        let ticket = self.ocr_ticket;
        self.error = None;
        let language = self.language;
        if let Some(old) = self.original.take() {
            let _ = w.drop_image(old);
        }
        self.original = Some(render_bitmap(b.clone()));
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
                        if let Some(Product::Text(field)) = &mut this.product {
                            let text = &mut field.buffer;
                            if text.marked.is_some() || previous.as_deref() != Some(text.value()) {
                                this.error = Some("编辑内容已变更，已保留现有文字".into());
                                cx.notify();
                                return;
                            }
                            text.select(0..text.value().len());
                            text.replace(None, &value.text, false, None);
                            text.move_to(0, false);
                            field.reveal = true;
                        } else {
                            this.copied = false;
                            this.set_product(Product::Text(Box::new(Field::new(&value.text))));
                        }
                        this.ocr_tag = value.tag;
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn leave(&mut self, exit: Exit, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.live_session.is_some() {
            return;
        }
        self.review.stop();
        if matches!(self.product, Some(Product::Video(_))) && self.discard != Some(exit) {
            self.discard = Some(exit);
            self.error = Some(
                match exit {
                    Exit::Close => "录屏尚未保存。再次关闭会丢弃视频，也可先保存 MP4。",
                    Exit::Back => "再次确认将删除这段未保存的视频，也可直接保存",
                }
                .into(),
            );
            cx.notify();
            return;
        }
        if self.busy && self.mode == Mode::Ocr {
            self.ocr_ticket += 1;
            self.busy = false;
        }
        if exit == Exit::Close {
            self.command(Action::Cancel, w, cx);
            return;
        }
        self.discard = None;
        self.review = Default::default();
        self.product = None;
        if let Some(old) = self.product_image.take() {
            let _ = w.drop_image(old);
        }
        if let Some(old) = self.original.take() {
            let _ = w.drop_image(old);
        }
        self.expanded = false;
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
        self.discard = None;
        self.error = None;
        self.review.stop();
        let h = native::hwnd(w);
        let Some(p) = &self.product else { return };
        if self.closing || self.busy || self.composing() {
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
                Product::Text(field) => {
                    if action != Action::Copy {
                        return Ok(None);
                    }
                    let text = field.buffer.value();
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

    pub(super) fn render_product(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let m = self.map(w);
        let monitor = self.snap.scene.monitor(self.anchor);
        let sw = monitor.width() as f32 / m.scale;
        let sh = monitor.height() as f32 / m.scale;
        let width = (sw - 28.).min(if self.expanded { 1440. } else { 880. });
        let height = (sh - 28.).min(if self.expanded { 1040. } else { 620. });
        let x = m.x(monitor.x) + (sw - width) / 2.;
        let y = m.y(monitor.y) + (sh - height) / 2.;
        let inner = width - 36.;
        let source_h = if self.expanded {
            height - 84.
        } else {
            (height * 0.36).round()
        };
        let can_copy = !self.busy
            && !self.composing()
            && self
                .ocr_field()
                .is_some_and(|f| !f.buffer.value().trim().is_empty());
        let chip = |label: &'static str| {
            div()
                .id(label)
                .aria_label(label)
                .rounded(px(8.))
                .px(px(12.))
                .h(px(34.))
                .flex()
                .items_center()
                .button(if self.busy { p.disabled } else { p.secondary })
                .child(label)
        };
        let toggle =
            |this: &mut Self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                if !this.composing() && !this.closing {
                    this.expanded = !this.expanded;
                    cx.notify();
                }
            };
        let mut header = at(x + 18., y, inner, 64.)
            .flex()
            .items_center()
            .gap(px(9.))
            .child(icon(Icon::Scan, 22., p.accent))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if self.expanded {
                        "原图"
                    } else {
                        "提取文字"
                    }),
            )
            .when(width > 560., |s| {
                s.child(
                    div()
                        .text_color(rgb(p.muted))
                        .text_size(px(13.))
                        .child(self.ocr_tag.clone()),
                )
            })
            .child(div().flex_1());
        if self.expanded {
            header = header.child(chip("返回编辑").on_click(cx.listener(toggle)));
        } else {
            header = header
                .child(
                    chip(self.language.label()).on_click(cx.listener(|this, _, _, cx| {
                        if !this.busy {
                            this.language = this.language.next();
                            cx.notify();
                        }
                    })),
                )
                .child(
                    chip(if self.busy { "识别中…" } else { "重试" })
                        .on_click(cx.listener(|this, _, w, cx| this.start_ocr(w, cx))),
                );
        }
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(p.base))
            .track_focus(&self.focus)
            .font(ui_font())
            .text_size(px(14.))
            .line_height(px(21.))
            .text_color(rgb(p.text))
            .on_key_down(cx.listener(Self::key))
            .child(
                img(self.image.clone())
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            .child(div().absolute().size_full().bg(rgba(0x0c1025c9)))
            .child(
                at(x, y, width, height)
                    .rounded(px(18.))
                    .bg(rgb(p.panel))
                    .shadow_lg(),
            )
            .child(header.child(self.close_button(34., cx)));
        if let Some(original) = &self.original {
            let size = original.size(0);
            let (iw, ih) = fit(
                (size.width.0 as f32, size.height.0 as f32),
                ((inner - 24.).max(1.), (source_h - 24.).max(1.)),
            );
            let label = if self.expanded {
                "返回编辑"
            } else {
                "放大原图"
            };
            root = root.child(
                at(x + 18., y + 64., inner, source_h)
                    .id("ocr-source")
                    .aria_label(label)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(p.base))
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgb(p.accent)))
                    .tooltip(move |_, cx| cx.new(|_| Tip(label)).into())
                    .on_click(cx.listener(toggle))
                    .child(
                        img(original.clone())
                            .flex_none()
                            .w(px(iw))
                            .h(px(ih))
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        }
        if self.expanded {
            return root;
        }
        let Some(Product::Text(field)) = &mut self.product else {
            unreachable!()
        };
        let count = field.buffer.value().chars().count();
        let body = field.render(Kind::Ocr, !self.closing, &self.focus, cx);
        let top = 64. + source_h + 46.;
        root = root
            .child(
                at(x + 20., y + top - 44., inner - 4., 44.)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("识别结果"))
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(p.muted))
                            .text_size(px(12.))
                            .child(format!("{count} 字符")),
                    )
                    .child(
                        div()
                            .id("expand-source")
                            .button(p.quiet)
                            .px(px(8.))
                            .h(px(30.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(13.))
                            .child(icon(Icon::Search, 15., p.muted))
                            .child("放大原图")
                            .on_click(cx.listener(toggle)),
                    ),
            )
            .child(at(x + 18., y + top, inner, height - top - 70.).child(body));
        let footer = at(x + 18., y + height - 66., inner, 62.)
            .flex()
            .items_center()
            .gap(px(9.));
        if self.copied {
            return root.child(
                footer
                    .justify_center()
                    .text_color(rgb(p.success))
                    .child("已复制到剪贴板"),
            );
        }
        let hint = div()
            .flex_1()
            .min_w_0()
            .text_size(px(13.))
            .when(self.error.is_some(), |s| {
                s.rounded(px(8.)).bg(rgb(p.error_bg)).p(px(6.))
            })
            .text_color(rgb(if self.error.is_some() {
                p.error
            } else {
                p.muted
            }))
            .child(self.error.clone().unwrap_or_else(|| {
                if width > 530. && !field.editing() {
                    "点击识别结果定位光标，或按方向键开始编辑".into()
                } else if width > 530. {
                    "Ctrl + Z 撤销修改".into()
                } else {
                    String::new()
                }
            }));
        root.child(
            footer
                .child(hint)
                .child(chip("重选").on_click(cx.listener(|this, _, w, cx| {
                    if !this.busy && !this.composing() {
                        this.leave(Exit::Back, w, cx);
                        this.selection.reset();
                    }
                })))
                .child(
                    div()
                        .id("复制文字")
                        .aria_label("复制文字")
                        .h(px(36.))
                        .px(px(16.))
                        .rounded(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .button(if can_copy { p.primary } else { p.disabled })
                        .when(can_copy, |s| {
                            s.on_click(cx.listener(|this, _, w, cx| {
                                this.publish_product(Action::Copy, w, cx)
                            }))
                        })
                        .child(icon(
                            Icon::Copy,
                            16.,
                            if can_copy {
                                p.primary.fg
                            } else {
                                p.disabled.fg
                            },
                        ))
                        .child("复制文字"),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_crop_fits_both_wide_and_tall_previews() {
        for (w, h) in [(560., 180.), (99., 4096.), (4096., 84.), (288., 288.)] {
            let (x, y) = fit((w, h), (820., 199.));
            assert!(x <= 820.01 && y <= 199.01);
            assert!((x / y - w / h).abs() < 0.001);
        }
    }
}
