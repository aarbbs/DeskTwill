mod editor;
mod session;
mod tools;
pub(in crate::ui::launcher) use session::Session;
mod grid;
use self::editor::Editor;
pub(in crate::ui::launcher) use self::editor::Leave;
use super::*;
use crate::{
    ui::associations::IMAGES,
    viewer::{Decoder, Picture, siblings},
};
use gpui::{ExternalPaths, MouseButton, MouseDownEvent, MouseMoveEvent, ScrollEvent, img};
use std::{path::PathBuf, sync::Arc};

pub(in crate::ui) static VIEWER: Plugin = Plugin {
    id: "viewer",
    version: "1.3.0",
    title: "图片工具",
    description: "在独立窗口看图、编辑，或转换图片格式。",
    change: Some(Change {
        published: "2027-01-01",
        summary: "切换工具时保留独立看图窗口。支持大图分条导出和四种图片格式转换。",
    }),
    icon: Icon::Picture,
    section: Section::Viewer,
    enabled_by_default: true,
    render: Launcher::viewer_panel,
    home_label: None,
    pages: &[],
    keys: 0..0,
    shortcut: None,
    consent: None,
    load: |_, _| Ok(()),
};

#[derive(Default)]
pub(in crate::ui::launcher) struct Viewer {
    editor: Option<Editor>,
    conversion: tools::Conversion,
    decoder: Arc<Decoder>,
    cache: grid::Cache,
    partial: Option<Task<()>>,
    center: std::rc::Rc<std::cell::Cell<gpui::Point<gpui::Pixels>>>,
    task: Option<Task<()>>,
    path: Option<PathBuf>,
    folder: Option<(Vec<PathBuf>, usize)>,
    picture: Option<Picture>,
    error: Option<String>,
    notice: Option<String>,
    zoom: Option<f32>,
    pan: [f32; 2],
    drag: Option<gpui::Point<gpui::Pixels>>,
    area: [f32; 2],
    pub(in crate::ui::launcher) scale_factor: f32,
    pub(in crate::ui::launcher) fullscreen: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Open,
    Window,
    Select,
    Convert,
    Output(crate::viewer::edit::Format),
    Edit,
    Defaults,
    SkipDefaults,
    Previous,
    Next,
    Smaller,
    Larger,
    Actual,
    Fit,
    Rotate,
    Fullscreen,
}

fn anchor_pan(pan: [f32; 2], anchor: [f32; 2], factor: f32) -> [f32; 2] {
    std::array::from_fn(|i| anchor[i] + (pan[i] - anchor[i]) * factor)
}

const MIN: f32 = 0.001;
const MAX: f32 = 32.;

impl Viewer {
    pub(in crate::ui::launcher) fn clear(&mut self, cx: &mut Context<Launcher>) {
        self.end_edit(cx);
        self.cache.clear(cx);
        if let Some(pic) = self.picture.take() {
            cx.drop_image(pic.image, None);
        }
        *self = Self::default();
    }

    #[cfg(all(test, feature = "visual-tests"))]
    pub(in crate::ui::launcher) fn preview_path(&self) -> &'static str {
        if self.editor.is_some() {
            ".local/previews/viewer-edit.png"
        } else if self.picture.is_some() {
            ".local/previews/viewer.png"
        } else {
            ".local/previews/viewer-empty.png"
        }
    }

    #[cfg(test)]
    pub(in crate::ui::launcher) fn picture_width(&self) -> u32 {
        self.picture.as_ref().map_or(0, |p| p.width)
    }

    #[cfg(all(test, feature = "visual-tests"))]
    pub(in crate::ui::launcher) fn bench_frame(&self, window: &Window) {
        crate::ui::smoke::viewer_benchmark::frame(
            window,
            self.ratio(),
            self.pan,
            self.picture.is_some(),
            self.partial.is_none()
                && (self.picture.as_ref().is_none_or(|pic| pic.tiles.is_none())
                    || self.cache.ready),
            self.error.as_deref().or(self.cache.error.as_deref()),
        );
    }

    fn ratio(&self) -> f32 {
        self.zoom.unwrap_or_else(|| {
            self.picture.as_ref().map_or(1., |p| {
                let fit = (self.area[0] / p.width as f32).min(self.area[1] / p.height as f32);
                (fit * self.scale_factor).min(1.)
            })
        })
    }

    fn clamp_pan(&mut self) {
        if let Some(pic) = &self.picture {
            let scale = self.ratio() / self.scale_factor;
            for (i, side) in [pic.width, pic.height].into_iter().enumerate() {
                let max = ((side as f32 * scale - self.area[i]) * 0.5).max(0.);
                self.pan[i] = self.pan[i].clamp(-max, max);
            }
        }
    }

    fn can(&self, action: Op, busy: bool) -> bool {
        if busy || self.editor.is_some() {
            return false;
        }
        match action {
            Op::Window | Op::Select | Op::Defaults | Op::SkipDefaults => true,
            Op::Output(f) => self.conversion.format != f,
            Op::Convert => self.conversion.ready(),
            Op::Fullscreen => self.fullscreen || self.picture.is_some(),
            _ if self.task.is_some() && self.partial.is_none() => false,
            Op::Edit | Op::Rotate | Op::Previous | Op::Next if self.partial.is_some() => false,
            Op::Open => true,
            Op::Previous | Op::Next => {
                self.path.is_some()
                    && self.folder.as_ref().is_none_or(|(paths, i)| {
                        if action == Op::Previous {
                            *i > 0
                        } else {
                            *i + 1 < paths.len()
                        }
                    })
            }
            _ if self.picture.is_none() => false,
            Op::Smaller => self.ratio() > MIN,
            Op::Larger => self.ratio() < MAX,
            Op::Fit => self.zoom.is_some(),
            Op::Rotate => true,
            Op::Edit => self
                .picture
                .as_ref()
                .is_some_and(|p| p.image.frame_count() == 1),
            Op::Actual => self.zoom != Some(1.),
        }
    }
}

impl Launcher {
    pub(in crate::ui) fn queue_image(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.picture_window
            && self.prompt.is_none()
            && VIEWER.enabled(&self.prefs)
            && !self.busy
        {
            // A launcher hidden in the tray may not receive a paint pass.
            self.open_picture_window(Some(path), cx);
        } else {
            self.incoming_image = Some(path);
            cx.notify();
        }
    }

    // Keep the newest request while a capture, modal or another decode is active.
    pub(in crate::ui::launcher) fn dispatch_image(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.incoming_image.is_none()
            || self.prompt.is_some()
            || self.busy
            || (self.viewer.task.is_some() && self.viewer.partial.is_none())
            || self.library.composing()
        {
            return;
        }
        if self.guard_edit(Leave::Incoming, w, cx) {
            return;
        }
        let path = self.incoming_image.take().unwrap();
        if !VIEWER.enabled(&self.prefs) {
            self.library_command(Command::Go(Section::Market), w, cx);
            self.viewer_disabled();
            return;
        }
        if self.picture_window {
            self.viewer.folder = None;
            self.load_image(path, cx);
        } else {
            self.open_picture_window(Some(path), cx);
        }
    }

    pub(in crate::ui::launcher) fn dismiss_defaults(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.viewer_defaults_seen {
            if self.picture_window {
                self.prefs.viewer_defaults_seen = true;
                desktop::pictures::seen(self.tray.handle());
                cx.notify();
                return;
            }
            let mut prefs = self.prefs.clone();
            prefs.viewer_defaults_seen = true;
            if let Err(e) = self.apply_options(prefs, cx) {
                self.viewer.notice = Some(e.to_string());
            } else if let Some(h) = self.pictures.window() {
                desktop::pictures::dismiss(h);
            }
        }
    }

    pub(in crate::ui::launcher) fn configure_viewer(&mut self, cx: &mut Context<Self>) {
        if !VIEWER.enabled(&self.prefs) || self.busy {
            return;
        }
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async { IMAGES.configure() }).await;
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                match result {
                    Ok((count, detected)) => {
                        let extra = if detected { "" } else { "未能检测可选解码器，仅登记内置格式。" };
                        app.viewer.notice = Some(format!("{extra}已登记 {count} 种扩展名。在 Windows「默认应用」中找到 DeskTwill，逐项确认所有图片格式。"));
                        app.dismiss_defaults(cx);
                    }
                    Err(e) => app.viewer.notice = Some(format!("无法设置默认看图应用。{e}")),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn load_image(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let v = &mut self.viewer;
        v.end_edit(cx);
        v.cache.clear(cx);
        if let Some(old) = v.picture.take() {
            cx.drop_image(old.image, None);
        }
        v.path = Some(path.clone());
        v.notice = None;
        v.error = None;
        v.zoom = None;
        v.pan = [0.; 2];
        v.drag = None;
        let decoder = v.decoder.clone();
        let (send, recv) = async_channel::bounded::<Picture>(1);
        v.partial = Some(cx.spawn(async move |this, cx| {
            while let Ok(pic) = recv.recv().await {
                if this
                    .update(cx, |app, cx| {
                        let v = &mut app.viewer;
                        if let Some(old) = v.picture.replace(pic) {
                            cx.drop_image(old.image, None);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        v.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { decoder.load(&path, Some(send)) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let v = &mut app.viewer;
                v.task = None;
                v.partial = None;
                if let Some(old) = v.picture.take() {
                    cx.drop_image(old.image, None);
                }
                match result {
                    Ok(pic) => v.picture = Some(pic),
                    Err(e) => v.error = Some(e.to_string()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn step_image(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some((paths, index)) = &mut self.viewer.folder {
            let next = if forward {
                *index + 1
            } else {
                index.wrapping_sub(1)
            };
            if let Some(path) = paths.get(next) {
                *index = next;
                let path = path.clone();
                self.load_image(path, cx);
            } else {
                self.viewer.notice = Some(
                    if forward {
                        "已是最后一张"
                    } else {
                        "已是第一张"
                    }
                    .into(),
                );
            }
            return;
        }
        let Some(path) = self.viewer.path.clone() else {
            return;
        };
        self.viewer.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let paths = siblings(&path)?;
                    let index = paths
                        .iter()
                        .position(|p| p == &path)
                        .or_else(|| {
                            paths
                                .iter()
                                .position(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
                        })
                        .ok_or_else(|| anyhow::anyhow!("原图已移动，请重新打开。"))?;
                    Ok::<_, anyhow::Error>((paths, index))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.viewer.task = None;
                match result {
                    Ok(folder) => {
                        app.viewer.folder = Some(folder);
                        app.step_image(forward, cx);
                    }
                    Err(e) => app.viewer.notice = Some(e.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn viewer_action(&mut self, action: Op, w: &mut Window, cx: &mut Context<Self>) {
        if !VIEWER.enabled(&self.prefs)
            || !self.viewer.can(action, self.busy)
            || self.prompt.is_some()
        {
            return;
        }
        w.focus(&self.focus, cx);
        self.viewer.notice = None;
        match action {
            Op::Window => self.open_picture_window(None, cx),
            Op::Output(f) => self.viewer.conversion.format = f,
            Op::Convert => self.convert_picture(w, cx),
            Op::Open | Op::Select => {
                // Keep the owner alive and defer other shell requests until the dialog closes.
                self.busy = true;
                let owner = native::hwnd(w);
                cx.spawn(async move |this, cx| {
                    let result = IMAGES.pick(owner, None).await;
                    let _ = this.update(cx, |app, cx| {
                        app.busy = false;
                        if app.library.section == Section::Viewer && VIEWER.enabled(&app.prefs) {
                            match result {
                                Ok(Some(path)) if action == Op::Select => {
                                    app.select_conversion(path, cx)
                                }
                                Ok(Some(path)) => app.queue_image(path, cx),
                                Ok(None) => {}
                                Err(e) => app.viewer.notice = Some(e.to_string()),
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Op::Defaults => self.configure_viewer(cx),
            Op::SkipDefaults => self.dismiss_defaults(cx),
            Op::Edit => self.begin_edit(cx),
            Op::Fullscreen => w.toggle_fullscreen(),
            Op::Rotate => {
                let Some(pic) = self.viewer.picture.clone() else {
                    return;
                };
                self.viewer.task = Some(cx.spawn(async move |this, cx| {
                    let rotated = cx
                        .background_executor()
                        .spawn(async move { pic.clockwise() })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        let v = &mut app.viewer;
                        v.task = None;
                        v.pan = [0.; 2];
                        v.cache.clear(cx);
                        if let Some(old) = v.picture.replace(rotated) {
                            cx.drop_image(old.image, None);
                        }
                        cx.notify();
                    });
                }));
            }
            Op::Previous | Op::Next => self.step_image(action == Op::Next, cx),
            _ => {
                let v = &mut self.viewer;
                let ratio = v.ratio();
                v.zoom = match action {
                    Op::Actual => Some(1.),
                    Op::Fit => None,
                    Op::Larger => Some((ratio * 1.25).min(MAX)),
                    _ => Some((ratio / 1.25).max(MIN)),
                };
                if v.picture.as_ref().is_some_and(|pic| pic.tiles.is_some()) {
                    if matches!(action, Op::Larger | Op::Smaller) {
                        v.cache.zoom_changed(cx);
                    } else {
                        v.cache.settle = None;
                    }
                }
                let factor = v.ratio() / ratio;
                v.pan = v.pan.map(|coord| coord * factor);
                v.clamp_pan();
            }
        }
        cx.notify();
    }

    pub(in crate::ui::launcher) fn viewer_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.viewer.editor.is_some() {
            return self.edit_key(e, w, cx);
        }
        let m = e.keystroke.modifiers;
        if !self.picture_window && !(m.control && e.keystroke.key == "o") {
            return false;
        }
        let op = match e.keystroke.key.as_str() {
            "o" if m.control => Op::Open,
            "e" if m.control => Op::Edit,
            _ if m.control || m.alt || m.platform => return false,
            "escape" if w.is_fullscreen() => Op::Fullscreen,
            "f11" => Op::Fullscreen,
            "r" => Op::Rotate,
            "left" => Op::Previous,
            "right" => Op::Next,
            "+" | "=" => Op::Larger,
            "-" => Op::Smaller,
            "0" => Op::Fit,
            "1" => Op::Actual,
            _ => return false,
        };
        if !e.is_held || matches!(op, Op::Larger | Op::Smaller) {
            self.viewer_action(op, w, cx);
        }
        true
    }

    fn viewer_panel(
        &mut self,
        plugin: &'static Plugin,
        size: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.viewer.editor.is_some() {
            return self.edit_panel(size, cx);
        }
        let p = palette(cx);
        const BAR: f32 = 48.;
        const GUIDE: f32 = 64.;
        let guide = !self.prefs.viewer_defaults_seen && !self.viewer.fullscreen;
        if !self.picture_window {
            return self.image_tools(plugin, size, cx);
        }
        let v = &mut self.viewer;
        v.area = if v.fullscreen {
            [f32::from(size.width), f32::from(size.height) - BAR]
        } else {
            [
                f32::from(size.width) - 2. * PAGE_INSET,
                f32::from(size.height)
                    - 16.
                    - REGULAR
                    - 14.
                    - EDGE
                    - BAR
                    - if guide { GUIDE + 14. } else { 0. },
            ]
        };
        v.clamp_pan();
        let layer = v.plan(cx);
        let v = &self.viewer;
        let button = |action, id: &'static str, label: &'static str, glyph, show: bool| {
            let style = p.available(
                if action == Op::Open || (guide && action == Op::Defaults) {
                    p.primary
                } else {
                    p.quiet
                },
                v.can(action, self.busy),
            );
            div()
                .id(id)
                .aria_label(label)
                .action_button(
                    style,
                    2,
                    cx.listener(move |app, _, w, cx| app.viewer_action(action, w, cx)),
                )
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .min_w(px(32.))
                .h(px(32.))
                .rounded(px(CONTROL_RADIUS))
                .text_size(px(13.))
                .when_some(glyph, |s, icon_id| s.child(icon(icon_id, 17., style.fg)))
                .when_else(show, |s| s.px(px(12.)).child(label), |s| s.help_tip(label))
        };
        let edit = || {
            let animated = v
                .picture
                .as_ref()
                .is_some_and(|p| p.image.frame_count() > 1);
            button(Op::Edit, "viewer-edit", "编辑图片", Some(Icon::Brush), true)
                .aria_keyshortcuts("Control+E")
                .help_tip(if animated {
                    "动图仅支持查看，编辑需要静态图片"
                } else {
                    "编辑图片  Ctrl+E"
                })
        };
        let header = div()
            .flex()
            .gap(px(10.))
            .when(v.picture.is_some(), |s| s.child(edit()))
            .when(!guide, |s| {
                s.child(button(
                    Op::Defaults,
                    "viewer-defaults",
                    "设置默认应用",
                    Some(Icon::Settings),
                    true,
                ))
            })
            .child(
                button(
                    Op::Open,
                    "viewer-open",
                    "打开图片",
                    Some(Icon::Folder),
                    true,
                )
                .aria_keyshortcuts("Control+O"),
            );
        let stage = div()
            .id("viewer-canvas")
            .relative()
            .overflow_hidden()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .bg(rgb(if v.fullscreen { 0x0d1216 } else { p.stage }))
            .on_drop(cx.listener(|app, paths: &ExternalPaths, _, cx| {
                if app.prompt.is_none() {
                    if let [path] = paths.paths() {
                        app.queue_image(path.clone(), cx);
                    } else {
                        app.viewer.notice = Some("请一次拖入一张图片。".into());
                        cx.notify();
                    }
                }
            }));
        let stage = if let Some(pic) = &v.picture {
            let scale = v.ratio() / v.scale_factor;
            let (width, height) = (pic.width as f32 * scale, pic.height as f32 * scale);
            let center = v.center.clone();
            let gestures = stage
                .cursor(gpui::CursorStyle::OpenHand)
                .on_scroll(cx.listener(|app, e: &ScrollEvent, w, cx| {
                    let delta = e.delta.pixel_delta(px(20.)).y;
                    if delta != px(0.) {
                        cx.stop_propagation();
                        let before = app.viewer.ratio();
                        let offset = e.position - app.viewer.center.get();
                        let old = app.viewer.pan;
                        app.viewer_action(
                            if delta > px(0.) {
                                Op::Larger
                            } else {
                                Op::Smaller
                            },
                            w,
                            cx,
                        );
                        let v = &mut app.viewer;
                        let factor = v.ratio() / before;
                        v.pan = anchor_pan(old, [offset.x.into(), offset.y.into()], factor);
                        v.clamp_pan();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, e: &MouseDownEvent, w, cx| {
                        if e.click_count == 2 {
                            app.viewer_action(
                                if app.viewer.zoom.is_some() {
                                    Op::Fit
                                } else {
                                    Op::Actual
                                },
                                w,
                                cx,
                            );
                        } else {
                            app.viewer.drag = Some(e.position);
                        }
                    }),
                )
                .on_mouse_move(cx.listener(|app, e: &MouseMoveEvent, _, cx| {
                    let v = &mut app.viewer;
                    if e.dragging()
                        && let Some(prev) = v.drag.replace(e.position)
                    {
                        v.pan[0] += f32::from(e.position.x - prev.x);
                        v.pan[1] += f32::from(e.position.y - prev.y);
                        v.clamp_pan();
                        cx.notify();
                    }
                    if !e.dragging() {
                        v.drag = None;
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|app, _, _, _| app.viewer.drag = None),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|app, _, _, _| app.viewer.drag = None),
                )
                .child(
                    gpui::canvas(
                        move |bounds, _, _| center.set(bounds.center()),
                        move |bounds, _, w, _| {
                            if let Some(layer) = layer {
                                layer.paint(bounds, w);
                            }
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                );
            if pic.tiles.is_some() {
                gestures
            } else {
                gestures.child(
                    img(pic.image.clone())
                        .id(("viewer-frame", pic.image.id.0))
                        .absolute()
                        .left(px((v.area[0] - width) / 2. + v.pan[0]))
                        .top(px((v.area[1] - height) / 2. + v.pan[1]))
                        .w(px(width))
                        .h(px(height))
                        .object_fit(gpui::ObjectFit::Fill),
                )
            }
        } else if v.task.is_some() {
            stage.child("正在打开图片…")
        } else if let Some(error) = &v.error {
            stage
                .px(px(32.))
                .text_center()
                .child(icon(Icon::Picture, 38., p.muted))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("无法显示图片"),
                )
                .child(
                    div()
                        .text_color(rgb(p.error))
                        .line_clamp(3)
                        .child(error.clone()),
                )
                .child("原文件未更改，可拖入其他图片或按 Ctrl+O 重新选择。")
        } else {
            stage
                .child(icon(Icon::Picture, 48., p.accent))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(19.))
                        .child("将图片拖到这里"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(rgb(p.muted))
                        .child("或按")
                        .child(keycap("Ctrl+O", p))
                        .child("选择本机文件"),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .text_size(px(13.))
                        .text_color(rgb(p.muted))
                        .child("JPEG、PNG、GIF、WebP、HEIC、AVIF、SVG、TIFF 等"),
                )
        };
        let name = v
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let bar = div()
            .h(px(BAR))
            .px(px(12.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .bg(rgb(p.panel))
            .text_size(px(12.))
            .text_color(rgb(p.muted))
            .when_some(name, |s, name| {
                s.child(button(
                    Op::Previous,
                    "viewer-previous",
                    "上一张  ←",
                    Some(Icon::Previous),
                    false,
                ))
                .when_some(v.folder.as_ref(), |s, (paths, index)| {
                    s.child(format!("{} / {}", index + 1, paths.len()))
                })
                .child(button(
                    Op::Next,
                    "viewer-next",
                    "下一张  →",
                    Some(Icon::Next),
                    false,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(clipped_text("viewer-name", name)),
                )
            })
            .when(v.path.is_none(), |s| {
                s.flex()
                    .justify_center()
                    .child("编辑结果另存为副本，原图保持不变")
            })
            .when_some(v.picture.as_ref(), |s, pic| {
                s.when(v.fullscreen, |s| s.child(edit()))
                    .child(format!("{} × {} px", pic.width, pic.height))
                    .child(div().mx(px(6.)).w(px(1.)).h(px(16.)).bg(rgb(p.line)))
                    .child(button(
                        Op::Smaller,
                        "viewer-out",
                        "缩小  −",
                        Some(Icon::Minus),
                        false,
                    ))
                    .child(
                        div()
                            .w(px(52.))
                            .text_center()
                            .child(format!("{:.0}%", v.ratio() * 100.)),
                    )
                    .child(button(
                        Op::Larger,
                        "viewer-in",
                        "放大  +",
                        Some(Icon::Plus),
                        false,
                    ))
                    .child(
                        button(Op::Actual, "viewer-actual", "1:1", None, true)
                            .help_tip("实际像素  1"),
                    )
                    .child(button(
                        Op::Rotate,
                        "viewer-rotate",
                        "顺时针旋转  R",
                        Some(Icon::Rotate),
                        false,
                    ))
                    .child(button(
                        Op::Fit,
                        "viewer-fit",
                        "适应窗口  0",
                        Some(Icon::Fit),
                        false,
                    ))
            })
            .when(v.picture.is_some() || v.fullscreen, |s| {
                s.child(button(
                    Op::Fullscreen,
                    "viewer-fullscreen",
                    if v.fullscreen {
                        "退出全屏  Esc"
                    } else {
                        "全屏  F11"
                    },
                    Some(if v.fullscreen {
                        Icon::Restore
                    } else {
                        Icon::Fullscreen
                    }),
                    false,
                ))
            });
        let page = if v.fullscreen {
            div().flex_1().flex().flex_col()
        } else {
            self.plugin_frame(plugin, header, cx)
        };
        page.when(guide, |s| s.child(self.defaults_guide(cx)))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(PANEL_RADIUS))
                    .overflow_hidden()
                    .child(stage)
                    .child(bar)
                    .when_some(
                        v.notice
                            .clone()
                            .or_else(|| v.cache.error.clone())
                            .or_else(|| {
                                (v.partial.is_some() && v.picture.is_some())
                                    .then(|| "正在逐行载入大图…".to_string())
                            }),
                        |s, msg| {
                            s.child(
                                div()
                                    .absolute()
                                    .top(px(10.))
                                    .left(px(12.))
                                    .right(px(12.))
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(CONTROL_RADIUS))
                                    .bg(rgb(p.panel))
                                    .text_size(px(13.))
                                    .child(msg),
                            )
                        },
                    ),
            )
    }
}
