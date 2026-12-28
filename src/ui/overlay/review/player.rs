use super::*;

fn time(frame: u32) -> String {
    let t = frame / FPS;
    format!("{:02}:{:02}", t / 60, t % 60)
}
impl Overlay {
    pub(super) fn seek(&mut self, frame: u32, play: bool) {
        let Some(Product::Video(r)) = &self.product else {
            return;
        };
        self.discard = None;
        self.error = None;
        self.review.stop();
        self.review.frame = frame.min(r.frames - 1);
        self.review.received = false;
        match r.decode(self.review.frame, play, self.review.audible) {
            Ok(stream) => self.review.stream = Some(stream),
            Err(_) => self.error = Some("预览解码失败，仍可保存 MP4".into()),
        }
    }
    pub(super) fn play_pause(&mut self) {
        let Some(Product::Video(r)) = &self.product else {
            return;
        };
        if self.review.playing() {
            self.review.stop();
        } else {
            let frame = if self.review.frame + 1 >= r.frames {
                0
            } else {
                self.review.frame
            };
            self.seek(frame, true);
        }
    }
    pub(super) fn toggle_audio(&mut self) {
        self.review.audible = !self.review.audible;
        if self.review.playing() {
            self.seek(self.review.frame, true);
        }
    }
    fn receive_frame(&mut self, w: &mut Window) {
        let Some(stream) = &self.review.stream else {
            return;
        };
        w.request_animation_frame();
        if stream
            .sound_failed
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            self.review.audible = false;
            self.error = Some("音频设备不可用，已静音预览".into());
        }
        match stream.frames.try_recv() {
            Ok((frame, b)) => {
                if let Some(old) = self.product_image.replace(render_bitmap(b)) {
                    let _ = w.drop_image(old);
                }
                self.review.frame = frame;
                self.review.received = true;
                #[cfg(test)]
                if stream.playing && frame > 0 {
                    crate::ui::smoke::observed(512);
                }
            }
            Err(async_channel::TryRecvError::Closed) => {
                if !self.review.received
                    || stream.playing
                        && matches!(&self.product,Some(Product::Video(r)) if self.review.frame+1<r.frames)
                {
                    self.error = Some("回放中断，仍可保存 MP4".into());
                }
                self.review.stop();
            }
            Err(async_channel::TryRecvError::Empty) => {}
        }
    }
    pub(super) fn video_stage(&mut self, area: Rect, w: &mut Window, cx: &Context<Self>) -> Div {
        self.receive_frame(w);
        let Some(Product::Video(r)) = &self.product else {
            unreachable!()
        };
        let p = palette(cx);
        let m = self.map(w);
        let x = m.x(area.x);
        let width = area.width() as f32 / m.scale;
        let bottom = m.y(area.bottom);
        let y = m.y(area.y);
        let controls = bottom - 54.;
        let narrow = width < 530.;
        let frames = r.frames;
        let frame = self.review.frame;
        let playing = self.review.playing();
        let audible = self.review.audible;
        let pct = frame as f32 / frames.saturating_sub(1).max(1) as f32;
        let mut stage = div()
            .absolute()
            .size_full()
            .child(surface(area, m).rounded(px(13.)).bg(rgb(p.stage)));
        if self.product_image.is_none()
            && let Some(cover) = &r.poster
        {
            self.product_image = Some(render_bitmap(cover.clone()));
        }
        let available = (controls - y - 12.).max(1.);
        let scale = ((width - 16.) / r.size.0 as f32).min(available / r.size.1 as f32);
        let (fw, fh) = (r.size.0 as f32 * scale, r.size.1 as f32 * scale);
        let canvas = at(x + 8., y + 8., width - 16., available)
            .id("movie")
            .cursor_pointer()
            .overflow_hidden()
            .when_some(self.product_image.clone(), |s, b| {
                s.child(
                    img(b)
                        .absolute()
                        .left(px((width - 16. - fw) / 2.))
                        .top(px((available - fh) / 2.))
                        .w(px(fw))
                        .h(px(fh))
                        .object_fit(ObjectFit::Fill),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.play_pause();
                cx.notify();
            }));
        stage = stage.child(canvas);
        let start = x + if narrow { 58. } else { 124. };
        let end = x + width - if r.audio { 119. } else { 74. };
        let track = Rect::between(
            m.physical(start, controls + 11.),
            m.physical(end, controls + 42.),
        );
        let name = if playing { "暂停" } else { "播放" };
        stage = stage.child(
            card(x + 14., controls + 8., 36., 36.)
                .id("play")
                .aria_label(name)
                .rounded_full()
                .justify_center()
                .keyboard_button(p.primary, 1)
                .child(icon(
                    if playing { Icon::Pause } else { Icon::Play },
                    20.,
                    p.primary.fg,
                ))
                .tooltip(move |_, cx| cx.new(|_| Tip(name)).into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.play_pause();
                    cx.notify();
                })),
        );
        if !narrow {
            stage = stage.child(
                card(x + 61., controls, 60., 52.)
                    .text_color(rgb(p.text))
                    .text_size(px(13.))
                    .child(time(if pct >= 1. { frames } else { frame })),
            );
        }
        stage = stage
            .child(
                at(start, controls + 24., end - start, 5.)
                    .rounded_full()
                    .bg(rgb(p.line)),
            )
            .child(
                at(start, controls + 24., (end - start) * pct, 5.)
                    .rounded_full()
                    .bg(rgb(p.accent)),
            )
            .child(
                at(start + (end - start) * pct - 6., controls + 20., 13., 13.)
                    .rounded_full()
                    .bg(rgb(p.accent))
                    .border_2()
                    .border_color(rgb(p.panel))
                    .shadow_sm(),
            )
            .child(surface(track, m).cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    let play = this.review.playing();
                    this.review.stop();
                    this.review.drag = Some((track, play));
                    this.drag_review(this.point(w, e.position), cx);
                }),
            ))
            .child(
                card(end + 14., controls, 55., 52.)
                    .text_color(rgb(p.muted))
                    .text_size(px(13.))
                    .child(time(frames)),
            );
        if r.audio {
            stage = stage.child(
                card(x + width - 49., controls + 8., 36., 36.)
                    .id("volume")
                    .aria_label(if audible { "静音" } else { "播放录音" })
                    .rounded(px(8.))
                    .justify_center()
                    .keyboard_button(p.quiet, 1)
                    .child(icon(
                        if audible { Icon::Volume } else { Icon::Muted },
                        19.,
                        p.quiet.fg,
                    ))
                    .tooltip(move |_, cx| {
                        cx.new(|_| {
                            Tip(if audible {
                                "静音  M"
                            } else {
                                "播放录音  M"
                            })
                        })
                        .into()
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_audio();
                        cx.notify();
                    })),
            );
        }
        stage
    }
}
