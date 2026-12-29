//! Only an explicit Start reaches this worker. The overlay stays hidden until
//! capture and encoding have stopped, even on errors or cancellation.
mod long;
use super::*;
use crate::{
    border::Border,
    demo::{self, Effects, Options},
    frame::Bitmap,
    mic::{CANCEL, Controls, PAUSE, RUN, STOP, Track},
    scroll::{Step, Stitch},
    video::{Encoder, Recording},
};
use anyhow::Result;
use gpui::{WindowControlArea, WindowKind, WindowOptions};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

/// Closing the hidden parent must also stop an in-flight worker.
pub(super) struct Session(Arc<Controls>);
impl Drop for Session {
    fn drop(&mut self) {
        self.0.set(CANCEL);
    }
}

enum Captured {
    Video(Recording),
    Long(Bitmap, bool),
}

#[derive(Default)]
struct Progress {
    layers: Vec<demo::Layer>,
    epoch: u64,
    generation: u64,
    health: capture::Status,
    status: String,
    guide: &'static str,
    growth: u32,
    thumbnail: Option<Bitmap>,
}
struct Panel {
    mounted: Instant,
    keys: bool,
    health: capture::Status,
    hud: demo::hud::Hud,
    fault: bool,
    focus_denied: bool,
    video: bool,
    scroll: Option<Arc<long::Scroll>>,
    actions: async_channel::Sender<Action>,
    retry: Option<long::Notice>,
    guide: &'static str,
    growth: u32,
    signal: Arc<Controls>,
    progress: String,
    mic: bool,
    fps: u32,
    preview: Option<Arc<RenderImage>>,
    focus: FocusHandle,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.signal.set(CANCEL);
    }
}

impl Panel {
    fn finish_scroll(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.signal.state() != RUN && self.retry.is_none() {
            return;
        }
        self.retry = None;
        self.signal.set(if action == Action::Cancel {
            CANCEL
        } else {
            STOP
        });
        self.progress = match action {
            Action::Copy => "正在复制…",
            Action::Save => "正在保存…",
            Action::Cancel => "正在取消…",
        }
        .into();
        let _ = self.actions.try_send(action);
        cx.notify();
    }

    fn stop_video(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.signal.state(), RUN | PAUSE) {
            return;
        }
        self.hud.clear();
        self.signal.set(STOP);
        self.progress = "正在完成…".into();
        cx.notify();
    }
}
fn status_lines(
    progress: &str,
    health: capture::Status,
    mic: &'static str,
) -> (String, &'static str) {
    let frame = match health {
        capture::Status::Clear => return (progress.to_owned(), mic),
        capture::Status::Partial => "部分受限",
        capture::Status::Protected => "画面受限",
        capture::Status::Moving => "边界变化",
        capture::Status::Layout => "范围重试",
        capture::Status::Transfer => "取帧重试",
    };
    (progress.replacen("录制中", frame, 1), mic)
}

#[test]
fn restricted_frames_do_not_mask_recording() {
    let (frame, audio) = status_lines("录制中   00:07", capture::Status::Protected, "正在录音");
    assert_eq!(audio, "正在录音");
    assert!(frame.contains("受限") && frame.contains("00:07"));
    for mic in ["麦克风已静音", "麦克风已关闭", "正在录音", "设备已断开"] {
        for status in [
            capture::Status::Clear,
            capture::Status::Partial,
            capture::Status::Protected,
            capture::Status::Moving,
            capture::Status::Layout,
            capture::Status::Transfer,
        ] {
            let (s, m) = status_lines("录制中   01:09", status, mic);
            assert_eq!(m, mic);
            assert_eq!(s.contains("录制中"), status == capture::Status::Clear);
            assert!(s.ends_with("01:09"));
        }
    }
}

impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let running = matches!(self.signal.state(), RUN | PAUSE);
        let action = |label: &'static str, action: Option<Action>| {
            let finish = action == Some(Action::Copy);
            let enabled = running || self.retry.is_some();
            let style = if !enabled {
                p.disabled
            } else if self.video {
                p.danger
            } else if finish {
                p.primary
            } else {
                p.secondary
            };
            div()
                .id(label)
                .aria_label(label)
                .h(px(33.))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .text_size(px(14.))
                .keyboard_button(style, 1)
                .when(finish, |s| {
                    s.gap(px(5.)).child(icon(Icon::Copy, 16., style.fg))
                })
                .when(action == Some(Action::Save), |s| {
                    s.child(icon(Icon::Save, 17., style.fg))
                        .when(enabled, |s| s.help_tip("另存为 PNG"))
                })
                .when(action != Some(Action::Save), |s| s.child(label))
                .on_click(cx.listener(move |this, _, _w, cx| {
                    #[cfg(all(test, feature = "visual-tests"))]
                    if matches!(action, None | Some(Action::Copy)) {
                        _w.render_to_image()
                            .unwrap()
                            .save(if super::super::smoke::starting_restricted() {
                                ".local/previews/restricted-live.png"
                            } else if this.video {
                                ".local/previews/microphone-off.png"
                            } else {
                                ".local/previews/scroll-panel.png"
                            })
                            .unwrap();
                    }
                    if let Some(action) = action {
                        this.finish_scroll(action, cx)
                    } else {
                        this.stop_video(cx)
                    }
                }))
        };
        let paused = self.signal.state() == PAUSE;
        let off = self.signal.disabled.load(Ordering::SeqCst);
        let enabled = self.signal.unmuted.load(Ordering::SeqCst);
        let age = (self.mounted.elapsed().as_secs_f32() / 0.16).min(1.);
        if age < 1. {
            w.request_animation_frame()
        }
        let message = self.signal.label();
        let label = if !self.mic || off {
            "麦克风已关闭"
        } else if paused {
            "暂停中 · 麦克风已释放"
        } else if enabled {
            if message.is_empty() {
                "麦克风连接中"
            } else {
                message
            }
        } else if message.is_empty() {
            "麦克风已静音"
        } else {
            message
        };

        let (progress, audio) = status_lines(&self.progress, self.health, label);
        let pad_error = self.focus_denied && !self.signal.key_off.load(Ordering::SeqCst);
        let fault = if pad_error {
            "请点单键演示"
        } else {
            "浮层不可用"
        };
        let progress = if self.video
            && !paused
            && self.health == capture::Status::Clear
            && (pad_error || self.fault)
        {
            progress.replacen("录制中", fault, 1)
        } else {
            progress
        };
        let mut view = div()
            .opacity(0.6 + 0.4 * age)
            .size_full()
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .font(ui_font())
            .text_size(px(14.))
            .line_height(px(21.))
            .flex()
            .flex_col()
            .px(px(12.))
            .track_focus(&self.focus)
            .tab_group()
            .on_key_down(cx.listener(
                |this, e: &KeyDownEvent, w, cx| match e.keystroke.key.as_str() {
                    "tab" if e.keystroke.modifiers.shift => w.focus_prev(cx),
                    "tab" => w.focus_next(cx),
                    "escape" if this.video => this.stop_video(cx),
                    "escape" => this.finish_scroll(Action::Cancel, cx),
                    "enter" if this.focus.is_focused(w) && !this.video && !e.is_held => {
                        this.finish_scroll(Action::Copy, cx)
                    }
                    _ => {}
                },
            ))
            .child(
                div()
                    .h(px(53.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .window_control_area(WindowControlArea::Drag)
                            .child(div().size(px(9.)).rounded_full().bg(rgb(
                                if paused || self.retry.is_some() {
                                    p.warning
                                } else if self.video {
                                    p.error
                                } else {
                                    p.success
                                },
                            )))
                            .child(progress),
                    )
                    .when(self.video, |v| {
                        v.child(
                            div()
                                .id("pause")
                                .aria_label(if paused {
                                    "继续录制"
                                } else {
                                    "暂停录制"
                                })
                                .text_size(px(14.))
                                .keyboard_button(if running { p.secondary } else { p.disabled }, 1)
                                .rounded(px(8.))
                                .size(px(34.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(
                                    if paused { Icon::Play } else { Icon::Pause },
                                    18.,
                                    p.text,
                                ))
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    let v = this.signal.state();
                                    #[cfg(test)]
                                    super::super::smoke::observed(if v == PAUSE { 2 } else { 1 });
                                    #[cfg(all(test, feature = "visual-tests"))]
                                    if v == PAUSE {
                                        _w.render_to_image()
                                            .unwrap()
                                            .save(".local/previews/paused.png")
                                            .unwrap();
                                    }
                                    if matches!(v, RUN | PAUSE) {
                                        this.hud.clear();
                                        this.signal.set(if v == PAUSE { RUN } else { PAUSE });
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(!self.video, |s| {
                        s.child(action("取消", Some(Action::Cancel)))
                            .child(action("另存为 PNG", Some(Action::Save)))
                    })
                    .when(
                        self.video && self.keys && !self.signal.key_off.load(Ordering::SeqCst),
                        |s| {
                            let active = self.signal.pad.active();
                            let style =
                                if paused || !running || self.health != capture::Status::Clear {
                                    p.disabled
                                } else if active {
                                    p.selected
                                } else {
                                    p.secondary
                                };
                            s.child(
                                div()
                                    .id("demo")
                                    .aria_label("单键演示")
                                    .help_tip("演示单独的字母或数字。应用快捷键已自动显示")
                                    .w(px(92.))
                                    .justify_center()
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .rounded(px(9.))
                                    .keyboard_button(style, 1)
                                    .child(icon(Icon::Keys, 17., style.fg))
                                    .child(if active { "试键中" } else { "单键演示" })
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        if this.signal.state() == RUN
                                            && this.health == capture::Status::Clear
                                        {
                                            this.focus_denied =
                                                !this.signal.pad.activate(native::hwnd(w));
                                        }
                                        cx.notify();
                                    })),
                            )
                        },
                    )
                    .child(if self.video {
                        action("停止", None)
                    } else {
                        action(
                            if matches!(self.retry, Some(long::Notice::Failed(Action::Copy, _))) {
                                "重新复制"
                            } else {
                                "复制"
                            },
                            Some(Action::Copy),
                        )
                    })
                    .when(self.video, |s| {
                        s.child(
                            div()
                                .id("close-recording")
                                .aria_label("关闭录制并预览")
                                .size(px(30.))
                                .flex_none()
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .keyboard_button(if running { p.dismiss } else { p.disabled }, 1)
                                .when(running, |s| s.help_tip("停止录制并预览"))
                                .child(icon(Icon::Close, 17., p.dismiss.fg))
                                .on_click(cx.listener(|this, _, _, cx| this.stop_video(cx))),
                        )
                    }),
            );
        if self.video {
            let live_mic = enabled && !off && !paused;
            let can_mute = running && self.mic && !paused && !off;
            let key_on = self.keys && !self.signal.key_off.load(Ordering::SeqCst);
            let mic_tip = if !can_mute {
                audio
            } else if enabled {
                "静音"
            } else {
                "恢复麦克风"
            };
            let toggle = |id: &'static str, glyph, active: bool, can_toggle, tip: &'static str| {
                div()
                    .id(id)
                    .aria_label(tip)
                    .aria_toggled(active.into())
                    .keyboard_button(
                        p.available(if active { p.selected } else { p.quiet }, can_toggle),
                        1,
                    )
                    .w(px(36.))
                    .h(px(31.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(can_toggle, |s| s.help_tip(tip))
                    .child(studio::toggle_icon(glyph, active, p))
            };
            view = view.child(
                div()
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .h(px(39.))
                    .gap(px(8.))
                    .flex()
                    .items_center()
                    .child(
                        toggle("mic-toggle", Icon::Mic, live_mic, can_mute, mic_tip).when(
                            can_mute,
                            |s| {
                                s.on_click(cx.listener(|this, _, _w, cx| {
                                    if this.signal.state() != RUN
                                        || this.signal.disabled.load(Ordering::SeqCst)
                                    {
                                        return;
                                    }
                                    let _was_live =
                                        this.signal.unmuted.fetch_xor(true, Ordering::SeqCst);
                                    #[cfg(test)]
                                    super::super::smoke::observed(if _was_live { 4 } else { 8 });
                                    #[cfg(all(test, feature = "visual-tests"))]
                                    if _was_live {
                                        _w.render_to_image()
                                            .unwrap()
                                            .save(".local/previews/recording-panel.png")
                                            .unwrap();
                                    }
                                    *this.signal.message.lock().unwrap() = "";
                                    cx.notify();
                                }))
                            },
                        ),
                    )
                    .child(
                        div()
                            .id("mic-state")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .aria_label(audio)
                            .text_size(px(13.))
                            .text_color(rgb(if live_mic { p.success } else { p.muted }))
                            .child(clipped_text(
                                "mic-label",
                                format!("{} fps  ·  {audio}", self.fps),
                            )),
                    )
                    .when(running && self.mic && !off, |v| {
                        v.child(
                            div()
                                .id("disable-mic")
                                .aria_label("本段停麦")
                                .keyboard_button(p.dismiss, 1)
                                .rounded(px(6.))
                                .px(px(8.))
                                .py(px(4.))
                                .text_size(px(13.))
                                .child("本段停麦")
                                .help_tip("本段不能重新开启，之前的声音会保留")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.signal.disabled.store(true, Ordering::SeqCst);
                                    #[cfg(test)]
                                    super::super::smoke::observed(16);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(self.keys, |v| {
                        v.child(
                            toggle(
                                "keys-toggle",
                                Icon::Keys,
                                key_on,
                                running && key_on,
                                if key_on {
                                    "停止显示按键，本段不能重新开启"
                                } else {
                                    "本段已停止显示按键"
                                },
                            )
                            .when(running && key_on, |v| {
                                v.on_click(cx.listener(|this, _, _, cx| {
                                    this.signal.key_off.store(true, Ordering::SeqCst);
                                    #[cfg(test)]
                                    super::super::smoke::observed(32);
                                    this.signal.pad.clear();
                                    this.hud.clear();
                                    cx.notify();
                                }))
                            }),
                        )
                    }),
            );
        }
        if let Some(scroll) = &self.scroll {
            let automatic = scroll.automatic() && running;
            let guide = self
                .retry
                .as_ref()
                .map(long::Notice::text)
                .unwrap_or(if !running {
                    "正在处理长图"
                } else if !self.guide.is_empty() {
                    self.guide
                } else if automatic {
                    "自动向下滚动中"
                } else {
                    "将鼠标移入框内向下滚动"
                });
            view = view.child(
                div()
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .pt(px(11.))
                    .h(px(122.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(108.))
                            .h_full()
                            .rounded(px(6.))
                            .bg(rgb(p.stage))
                            .flex()
                            .justify_center()
                            .items_center()
                            .overflow_hidden()
                            .when_some(self.preview.clone(), |s, image| {
                                let size = image.size(0);
                                let k =
                                    (104. / size.width.0 as f32).min(106. / size.height.0 as f32);
                                s.child(
                                    img(image)
                                        .w(px(size.width.0 as f32 * k))
                                        .h(px(size.height.0 as f32 * k))
                                        .object_fit(ObjectFit::Fill),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(p.muted))
                            .text_size(px(13.))
                            .flex()
                            .flex_col()
                            .gap(px(7.))
                            .child(
                                div()
                                    .text_color(rgb(p.text))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(if !running {
                                        if matches!(self.retry, Some(long::Notice::Failed(..))) {
                                            "长图已保留，可重试".into()
                                        } else {
                                            "长图已保留".into()
                                        }
                                    } else if self.growth == 0 {
                                        "等待页面滚动".into()
                                    } else {
                                        format!("已拼接  +{} px", self.growth)
                                    }),
                            )
                            .child(
                                div()
                                    .text_color(rgb(
                                        if self.guide.is_empty() && self.retry.is_none() {
                                            p.success
                                        } else {
                                            p.warning
                                        },
                                    ))
                                    .child(guide.to_owned()),
                            )
                            .when(running, |s| {
                                s.child(
                                    div()
                                        .id("toggle-scroll")
                                        .aria_label(if automatic {
                                            "切回手动"
                                        } else {
                                            "自动滚动"
                                        })
                                        .rounded(px(7.))
                                        .h(px(32.))
                                        .keyboard_button(
                                            if running { p.secondary } else { p.disabled },
                                            1,
                                        )
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.))
                                        .child(icon(
                                            if automatic { Icon::Pause } else { Icon::Play },
                                            16.,
                                            if running { p.success } else { p.disabled.fg },
                                        ))
                                        .child(if automatic {
                                            "暂停并切回手动"
                                        } else {
                                            "自动滚动"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.signal.state() == RUN
                                                && let Some(scroll) = &this.scroll
                                            {
                                                scroll.toggle();
                                                this.guide = "";
                                                cx.notify();
                                            }
                                        })),
                                )
                            }),
                    ),
            );
        }
        view
    }
}

fn capture_frame(guard: &mut capture::Guard, area: Rect, video: bool, n: u32) -> capture::Frame {
    #[cfg(not(test))]
    {
        let _ = (video, n);
        guard.desktop(area)
    }
    #[cfg(test)]
    {
        use crate::frame::Surface;
        let offset = if video { (n * 5) % 400 } else { n.min(5) * 80 };
        let windows = || {
            let rect = match n {
                _ if video && super::super::smoke::starting_restricted() => area,
                6..=10 => Rect::new(area.x + 120, area.y, area.right + 80, area.bottom),
                11..=13 => area,
                14..=18 => Rect::new(area.x - 160, area.y, area.right - 130, area.bottom),
                22..=24 => area,
                _ => Rect::new(area.right, area.y, area.right + 160, area.bottom),
            };
            Ok(Scene::new(
                area,
                vec![area],
                vec![Surface {
                    rect,
                    exclusion: video.then_some(1),
                    opaque: true,
                    ..Default::default()
                }],
            ))
        };
        guard.grab(area, windows, || {
            anyhow::ensure!(!video || n != 28, "synthetic GDI error");
            crate::ui::sample::viewport(area.width() as u32, area.height() as u32, offset)
        })
    }
}

fn record(
    area: Rect,
    signal: Arc<Controls>,
    events: async_channel::Sender<Progress>,
    options: Options,
    known: Vec<usize>,
) -> Result<Option<Captured>> {
    let fps = options.rate.fps();
    let mut enc = Encoder::start(area.width() as u32, area.height() as u32, options.rate)?;
    let start = Instant::now();
    signal.start_clock();
    let mut effects = Effects::default();
    let mut shortcuts = demo::pad::Shortcuts::default();
    let track = if options.microphone {
        Some(Track::start(signal.clone(), start)?)
    } else {
        None
    };
    let mut guard = capture::Guard::with_known(known);
    let mut summary = [0u32; 6];
    let mut last_generation = signal.generation.load(Ordering::SeqCst);
    let mut still = None;
    let mut n = 0;
    let mut encoded = 0;
    let mut repeats = 0;
    while matches!(signal.state(), RUN | PAUSE) && !events.is_closed() {
        let generation = signal.generation.load(Ordering::SeqCst);
        if generation != last_generation {
            shortcuts.clear();
            effects.reset_after_gap();
            last_generation = generation;
        }
        if signal.state() == PAUSE {
            shortcuts.clear();
            effects.reset_after_gap();
            let _ = events.force_send(Progress {
                status: format!(
                    "已暂停  {:02}:{:02}",
                    encoded / fps / 60,
                    encoded / fps % 60
                ),
                ..Default::default()
            });
            std::thread::sleep(Duration::from_millis(40));

            continue;
        }
        let capture::Frame {
            image: mut frame,
            status: health,
        } = capture_frame(&mut guard, area, true, n);
        if health != capture::Status::Clear {
            signal.pad.clear();
            shortcuts.clear();
            effects.reset_after_gap();
        }
        if signal.state() != RUN {
            continue;
        }
        let mut layers = Vec::new();
        let epoch = signal.pad.epoch();
        if health == capture::Status::Clear && (options.pointer || options.clicks || options.keys) {
            let ms = signal.elapsed().as_millis() as u64;
            let mouse = demo::sample(area, options);
            #[cfg(test)]
            let mouse = if (29..=31).contains(&n) {
                demo::Mouse {
                    buttons: [false; 2],
                    ..mouse
                }
            } else {
                mouse
            };
            effects.mouse(mouse, ms);
            let keys = if !options.keys || signal.key_off.load(Ordering::SeqCst) {
                shortcuts.clear();
                Default::default()
            } else if signal.pad.active() {
                shortcuts.clear();
                signal.pad.snapshot()
            } else {
                shortcuts.sample(area, n);
                shortcuts.snapshot()
            };
            layers = effects.layers(frame.width, frame.height, options, &keys, ms);
            if epoch != signal.pad.epoch() || signal.key_off.load(Ordering::SeqCst) {
                layers.retain(|l| !l.badge)
            }
            for layer in &layers {
                layer.blend(&mut frame);
            }
            if options.pointer {
                effects.pointer(&mut frame)
            }
        }
        if signal.generation.load(Ordering::SeqCst) != generation {
            shortcuts.clear();
            effects.reset_after_gap();
            continue;
        }
        n += 1;
        let elapsed = signal.elapsed();
        let status = {
            let target = ((elapsed.as_secs_f64() * fps as f64) as u32 + 1).min(1800 * fps);
            let first = encoded;
            if still.is_none() {
                still = Some(frame.clone())
            }
            while encoded < target
                && signal.state() == RUN
                && signal.generation.load(Ordering::SeqCst) == generation
                && !(signal.key_off.load(Ordering::SeqCst) && layers.iter().any(|l| l.badge))
            {
                enc.push(&frame)?;
                summary[health as usize] += 1;
                encoded += 1;
            }
            repeats += (encoded - first).saturating_sub(1);
            let secs = elapsed.as_secs();
            format!("录制中   {:02}:{:02}", secs / 60, secs % 60)
        };
        let _ = events.force_send(Progress {
            status,
            layers,
            epoch,
            generation,
            health,
            ..Default::default()
        });
        if elapsed.as_secs() >= 1800 {
            break;
        }
        // Pace to absolute media time. Rounding one sleep per frame would
        // accumulate drift at 24/60 fps and force unnecessary duplicate frames.
        let deadline = Duration::from_secs_f64(encoded as f64 / fps as f64);
        while signal.state() == RUN && signal.elapsed() < deadline {
            let watch = (options.clicks || options.keys) && health == capture::Status::Clear;
            let wait = deadline.saturating_sub(signal.elapsed());
            std::thread::sleep(if watch {
                wait.min(Duration::from_millis(6))
            } else {
                wait
            });
            if watch
                && signal.state() == RUN
                && options.keys
                && !signal.key_off.load(Ordering::SeqCst)
                && !signal.pad.active()
            {
                shortcuts.sample(area, n);
            }
            if watch && options.clicks && signal.state() == RUN {
                effects.mouse(
                    demo::sample(area, options),
                    signal.elapsed().as_millis() as u64,
                );
            }
        }
    }
    if signal.state() == CANCEL || events.is_closed() {
        return Ok(None);
    }
    anyhow::ensure!(encoded > 0, "首帧尚未录入，请在计时开始后停止录制");
    let audio = track.map(|t| t.finish(encoded, options.rate)).transpose();
    let mut rec = enc.finish()?;
    rec.poster = still;
    rec.report = ["传输", "局部未录", "受限", "移动", "范围异常", "抓帧失败"]
        .into_iter()
        .zip(summary)
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| format!("{name} {n}"))
        .collect::<Vec<_>>()
        .join("  ·  ");
    if summary[0] == 0 && summary[1] == 0 {
        rec.report = format!("无可用画面  ·  {}", rec.report);
    }
    if repeats > 0 {
        rec.report.push_str(&format!("  ·  重复帧 {repeats}"));
    }
    if options.microphone {
        match audio {
            Ok(Some(Some(pcm))) => {
                if rec.attach(pcm).is_err() {
                    rec.warning = Some("音轨合并失败，仅保留画面");
                }
            }
            _ => rec.warning = Some("未获得麦克风数据，仅保留画面"),
        }
    }
    rec.review();
    #[cfg(test)]
    if rec.frames > 20 {
        if options.microphone {
            assert_eq!(rec.rate, crate::video::Rate::Smooth);
            assert!(options.keys && options.pointer && options.clicks);
        }
        assert!(rec.poster.is_some());
    }
    #[cfg(test)]
    if super::super::smoke::starting_restricted() {
        assert!(rec.report.contains("受限"));
        assert!(!rec.report.contains("传输"));
        println!("Started and stopped under full exclusion: {}", rec.report);
    }
    Ok(Some(Captured::Video(rec)))
}

impl Overlay {
    pub(super) fn start_live(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.start_capture(false, w, cx)
    }

    pub(super) fn start_capture(
        &mut self,
        automatic: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(area) = self.selection.chosen else {
            return;
        };
        let video = self.mode == Mode::Video;
        if self.busy || (!video && self.snap.scene.blocked(area)) {
            return;
        }
        if !video && (area.width() < 40 || area.height() < 60) {
            self.error = Some("滚动截图区域至少需要 40 × 60 px".into());
            cx.notify();
            return;
        }
        #[cfg(all(test, feature = "visual-tests"))]
        if !video {
            w.render_to_image()
                .unwrap()
                .save(".local/previews/long-selection.png")
                .unwrap();
        } else {
            w.render_to_image()
                .unwrap()
                .save(if self.snap.scene.blocked(area) {
                    ".local/previews/restricted-start.png"
                } else if self.recording.microphone {
                    ".local/previews/modes.png"
                } else {
                    ".local/previews/modes-default.png"
                })
                .unwrap();
        }
        self.busy = true;
        let options = self.recording;
        // Consent applies to one recording, including when returning from review.
        if video {
            self.recording = crate::demo::Options {
                rate: options.rate,
                pointer: self.prefs.pointer,
                ..Default::default()
            };
            self.studio.reset();
        }
        let scale = w.scale_factor();
        let signal = Arc::new(Controls::default());
        signal.unmuted.store(options.microphone, Ordering::SeqCst);
        self.live_session = Some(Session(signal.clone()));
        let monitor = self.snap.scene.monitor(self.anchor);
        let hwnd = native::hwnd(w);
        let overlay_bounds = self.snap.scene.desktop;
        let known = self.snap.scene.exclusions().collect();
        let services = self.services;
        self.error = None;
        cx.spawn_in(w, async move |view, cx| {
            native::remove_escape(hwnd);
            let mut published = None;
            let result = async {
                let hidden = native::Hidden::hide(hwnd)?;
                let scroll = (!video).then(|| Arc::new(long::Scroll::new(area, automatic)));
                let panel_scroll = scroll.clone();
                let border = Border::show(area, scale, video)?;
                let button = signal.clone();
                let (actions, requests) = async_channel::bounded(1);
                let panel = cx
                    .update(|_, cx| {
                        cx.open_window(
                            WindowOptions {
                                titlebar: super::super::title("DeskTwill · 采集中"),
                                kind: WindowKind::PopUp,
                                show: false,
                                focus: false,
                                is_resizable: false,
                                is_minimizable: false,
                                ..Default::default()
                            },
                            move |w, cx| {
                                cx.new(|cx| {
                                    #[cfg(test)]
                                    services.observe(w, cx, "panel");
                                    Theme::watch(w, cx);
                                    let panel = cx.weak_entity();
                                    w.on_window_should_close(cx, move |_, cx| {
                                        if !video {
                                            return true;
                                        }
                                        panel
                                            .update(cx, |p: &mut Panel, cx| p.stop_video(cx))
                                            .is_err()
                                    });
                                    let focus = cx.focus_handle();
                                    w.focus(&focus, cx);
                                    Panel {
                                        mounted: Instant::now(),
                                        keys: options.keys,
                                        health: capture::Status::Clear,
                                        hud: Default::default(),
                                        fault: false,
                                        focus_denied: false,
                                        video,
                                        scroll: panel_scroll,
                                        actions,
                                        retry: None,
                                        guide: "",
                                        growth: 0,
                                        focus,
                                        signal: button,
                                        mic: options.microphone,
                                        fps: options.rate.fps(),
                                        progress: "准备中…".into(),
                                        preview: None,
                                    }
                                })
                            },
                        )
                    })?
                    .await?;
                let handle = panel.update(cx, |_, w, _| native::hwnd(w))?;
                let result = if let Err(e) = native::live_controls(handle, monitor, area, video) {
                    Err(e)
                } else {
                    let (tx, rx) = async_channel::bounded(1);
                    let mut paused = false;
                    let control = signal.clone();
                    let worker = cx.background_executor().spawn(async move {
                        if let Some(scroll) = scroll {
                            scroll.collect(area, signal, tx, known)
                        } else {
                            record(area, signal, tx, options, known)
                        }
                    });
                    while let Ok(event) = rx.recv().await {
                        if video && paused != (control.state() == PAUSE) {
                            paused = !paused;
                            if border.update(scale, paused).is_err() {
                                control.set(STOP);
                            }
                        }
                        if panel
                            .update(cx, |p, w, cx| {
                                if let Some(b) = event.thumbnail {
                                    if let Some(old) = p.preview.take() {
                                        let _ = w.drop_image(old);
                                    }
                                    p.preview = Some(render_bitmap(b));
                                }
                                p.health = event.health;
                                if control.state() == RUN
                                    && event.generation == control.generation.load(Ordering::SeqCst)
                                    && event.epoch == control.pad.epoch()
                                    && !(control.key_off.load(Ordering::SeqCst)
                                        && event.layers.iter().any(|l| l.badge))
                                    && !p.fault
                                {
                                    if p.hud.show(area, &event.layers).is_err() {
                                        p.fault = true;
                                        p.hud.clear()
                                    } else {
                                        control.pad.attach_badge(p.hud.key_window(&event.layers));
                                    }
                                } else {
                                    p.hud.clear()
                                }
                                if matches!(control.state(), RUN | PAUSE) {
                                    p.progress = event.status;
                                    p.guide = event.guide;
                                    p.growth = event.growth;
                                }
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    match worker.await {
                        Ok(Some(Captured::Video(rec))) => Ok(Some(Product::Video(Arc::new(rec)))),
                        Ok(Some(Captured::Long(image, limit))) => {
                            published =
                                long::publish(panel, requests, services, image, limit, cx).await;
                            Ok(None)
                        }
                        Ok(None) => Ok(None),
                        Err(e) => Err(e),
                    }
                };
                let _ = panel.update(cx, |p, w, _| {
                    p.hud.clear();
                    native::remove_escape(native::hwnd(w));
                    if let Some(old) = p.preview.take() {
                        let _ = w.drop_image(old);
                    }
                    w.remove_window();
                });
                if published.is_some() {
                    hidden.keep_hidden();
                }
                result
            }
            .await;
            let _ = view.update_in(cx, |this, w, cx| {
                this.live_session = None;
                this.busy = false;
                if let Some(message) = published {
                    this.closing = true;
                    let _ = this.done.try_send(Finish::Message(message));
                    w.remove_window();
                    return;
                }
                let _ = native::show_overlay(hwnd, overlay_bounds);
                match result {
                    Ok(Some(product)) => this.set_product(product),
                    Ok(None) => this.error = None,
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
