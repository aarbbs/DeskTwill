//! Review before publishing. A cancelled dialog leaves the result available.
use super::*;
use crate::{ocr, output, video::Recording};
use anyhow::{Result, ensure};

use super::super::text_field::{Field, Kind};

pub(super) enum Product {
    Video(Arc<Recording>),
    Text(Box<Field>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Exit {
    Back,
    Reselect,
    Retry,
    Close,
}

// Use explicit dimensions. Intrinsic image size can otherwise expand a GPUI flex item
// past its clipping container before ObjectFit is applied.
fn fit(source: (f32, f32), space: (f32, f32)) -> (f32, f32) {
    let scale = (space.0 / source.0).min(space.1 / source.1);
    (source.0 * scale, source.1 * scale)
}

fn needs_confirmation(product: Option<&Product>, baseline: &str) -> bool {
    match product {
        Some(Product::Video(_)) => true,
        Some(Product::Text(field)) => field.buffer.value() != baseline,
        None => false,
    }
}

#[test]
fn changed_ocr_requires_confirmation() {
    let mut field = Field::new("识别");
    field.buffer.replace(None, "校对", false, None);
    let product = Product::Text(Box::new(field));
    assert!(needs_confirmation(Some(&product), "识别"));
    assert!(!needs_confirmation(
        Some(&Product::Text(Box::new(Field::new("原文")))),
        "原文"
    ));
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
            .keyboard_button(p.dismiss, 1)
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
        // Retry swaps the button while the worker runs. Keep keyboard routing
        // attached to the result page even when that element disappears.
        w.focus(&self.focus, cx);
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
                    Ok(value) if value.text.len() > crate::annotation::text::MAX_BYTES => {
                        this.error = Some("识别结果超过 64 KiB，请缩小选区分段识别".into());
                    }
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
                        this.ocr_baseline = this.ocr_field().unwrap().buffer.value().to_owned();
                        this.discard = None;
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
        if self.closing || self.live_session.is_some() || (self.busy && self.mode == Mode::Video) {
            return;
        }
        self.review.stop();
        if (self.busy && exit == Exit::Retry) || (self.ocr_field().is_some() && self.composing()) {
            return;
        }
        if needs_confirmation(self.product.as_ref(), &self.ocr_baseline)
            && (self.ocr_field().is_some() || self.discard != Some(exit))
        {
            if self.ocr_field().is_some() {
                w.focus(&self.focus, cx);
                self.expanded = false;
                self.discard = Some(exit);
                #[cfg(test)]
                crate::ui::smoke::observed(match exit {
                    Exit::Back => 1024,
                    Exit::Reselect => 2048,
                    Exit::Close => 4096,
                    Exit::Retry => 8192,
                });
                cx.notify();
                return;
            }
            self.discard = Some(exit);
            self.error = Some(
                match exit {
                    Exit::Close => "录屏尚未保存。再次关闭会丢弃视频，也可先保存视频。",
                    _ => "再次确认将删除这段未保存的视频，也可直接保存",
                }
                .into(),
            );
            cx.notify();
            return;
        }
        self.finish_exit(exit, w, cx);
    }

    fn finish_exit(&mut self, exit: Exit, w: &mut Window, cx: &mut Context<Self>) {
        self.discard = None;
        if exit == Exit::Retry {
            self.start_ocr(w, cx);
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
        w.focus(&self.focus, cx);
        if exit == Exit::Reselect {
            self.selection.reset();
        }
        self.ocr_baseline.clear();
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
        if self.closing || self.busy || self.composing() {
            return;
        }
        self.discard = None;
        self.error = None;
        self.review.stop();
        let h = native::hwnd(w);
        let Some(p) = &self.product else { return };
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
                        assert_eq!(self.review.format, crate::video::Format::Mkv);
                        rec.save(".local/previews/demo-mic.mp4".as_ref())?;
                        rec.save(".local/previews/demo-mic.mkv".as_ref())?;
                        println!(
                            "Video with test silence: {} frames, audio={}",
                            rec.frames, rec.audio
                        );
                    }
                    if action != Action::Save {
                        return Ok(None);
                    }
                    let Some(path) = output::choose_path(h, Some(self.review.format))? else {
                        return Ok(None);
                    };
                    let rec = rec.clone();
                    self.busy = true;
                    cx.notify();
                    cx.spawn_in(w, async move |view, cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async move { rec.save(&path) })
                            .await;
                        let _ = view.update_in(cx, |this, w, cx| {
                            this.busy = false;
                            match result {
                                Ok(()) => {
                                    this.closing = true;
                                    let _ = this.done.try_send(Finish::Message("录屏已保存"));
                                    w.remove_window();
                                }
                                Err(e) => {
                                    this.error = Some(e.to_string());
                                    cx.notify();
                                }
                            }
                        });
                    })
                    .detach();
                    Ok(None)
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
                .keyboard_button(if self.busy { p.disabled } else { p.secondary }, 1)
                .child(label)
        };
        let toggle =
            |this: &mut Self, _: &gpui::ClickEvent, w: &mut Window, cx: &mut Context<Self>| {
                if !this.composing() && !this.closing && !this.busy {
                    w.focus(&this.focus, cx);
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
                        .id("ocr-language")
                        .aria_description(self.ocr_tag.clone())
                        .min_w_0()
                        .truncate()
                        .child(clipped_text(
                            "language",
                            match self.ocr_tag.split('-').next() {
                                Some("zh") => format!("本次识别 · 中文 ({})", self.ocr_tag),
                                Some("en") => format!("本次识别 · 英文 ({})", self.ocr_tag),
                                _ => format!("本次识别 · {}", self.ocr_tag),
                            },
                        )),
                )
            })
            .child(div().flex_1());
        if self.expanded {
            header = header.child(chip("返回编辑").on_click(cx.listener(toggle)));
        } else {
            header = header
                .child(
                    chip(match self.language {
                        ocr::Language::Auto => "下次自动",
                        ocr::Language::Chinese => "下次中文",
                        ocr::Language::English => "下次英文",
                    })
                    .on_click(cx.listener(|this, _, w, cx| {
                        if !this.busy {
                            w.focus(&this.focus, cx);
                            this.language = this.language.next();
                            cx.notify();
                        }
                    })),
                )
                .child(
                    chip(if self.busy { "识别中…" } else { "重试" })
                        .on_click(cx.listener(|this, _, w, cx| this.leave(Exit::Retry, w, cx))),
                );
        }
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(p.base))
            .track_focus(&self.focus)
            .tab_group()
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
        let count = field.buffer.characters();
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
                            .aria_label("放大原图")
                            .keyboard_button(p.quiet, 1)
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
        if let Some(exit) = self.discard {
            return root.child(
                footer
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(p.warning))
                            .child("校对内容尚未复制"),
                    )
                    .child(chip("继续编辑").on_click(cx.listener(|this, _, w, cx| {
                        w.focus(&this.focus, cx);
                        this.discard = None;
                        cx.notify();
                    })))
                    .child(
                        chip(if exit == Exit::Retry {
                            "放弃并重试"
                        } else {
                            "放弃修改"
                        })
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if this.discard == Some(exit) && !this.composing() {
                                this.finish_exit(exit, w, cx);
                            }
                        })),
                    ),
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
                    "请核对数字和标点，点击结果或按方向键编辑".into()
                } else if width > 530. {
                    "请核对数字和标点 · Ctrl + Z 撤销修改".into()
                } else {
                    String::new()
                }
            }));
        root.child(
            footer
                .child(hint)
                .child(chip("重选").on_click(cx.listener(|this, _, w, cx| {
                    if !this.busy && !this.composing() {
                        this.leave(Exit::Reselect, w, cx);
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
                        .keyboard_button(if can_copy { p.primary } else { p.disabled }, 1)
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
