mod crop;
mod input;
mod live;
mod loupe;
mod modes;
mod product;
#[cfg(all(test, feature = "visual-tests"))]
mod proof;
mod recovery;
mod restriction;
mod review;
mod studio;
mod toolbar;
use super::{
    Action, Finish, Retry, Services,
    icons::{Icon, icon},
    theme::{ButtonStyle, HoverHelp, Palette, Theme, bgra, clipped_text, palette},
    ui_font,
};
use crate::annotation::{self, Editor, Layout, Tool};
use crate::frame::Bitmap;
use crate::{
    capture,
    frame::{Scene, Snapshot},
    geometry::{Mapping, Point, Rect},
    native,
    selection::{Hit, Selection},
};
use gpui::{
    Context, CursorStyle, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, Render, RenderImage, Window, div, img, prelude::*, px,
    rgb, rgba,
};
use product::{Exit, Product};
use std::sync::Arc;
use toolbar::Bar;
pub(super) use toolbar::TOOLS;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Shot,
    Scroll,
    Video,
    Ocr,
}

pub(super) fn render_bitmap(b: Bitmap) -> Arc<RenderImage> {
    let pixels = image::RgbaImage::from_raw(b.width, b.height, b.bytes).expect("BGRA");
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

const ACCENT: u32 = 0x83edd2;
const RED: u32 = 0xff856e;

gpui::actions!(capture, [ToggleColorFormat]);

pub(super) fn loupe_binding() -> gpui::KeyBinding {
    // GPUI dispatches a standalone modifier on release, excluding Shift+Arrow etc.
    gpui::KeyBinding::new("shift", ToggleColorFormat, Some("Loupe"))
}

struct Preview {
    rect: Rect,
    image: Arc<RenderImage>,
}

pub(super) struct Overlay {
    snap: Arc<Snapshot>,
    crop: crop::Crop,
    mask_note: gpui::SharedString,
    image: Arc<RenderImage>,
    selection: Selection,
    loupe: loupe::Loupe,
    focus: FocusHandle,
    services: Services,
    done: async_channel::Sender<Finish>,
    attempted: Option<Rect>,
    resumed: bool,
    error: Option<String>,
    anchor: Point,
    closing: bool,
    editor: Editor,
    preview: Option<Preview>,
    rendered: Option<(Rect, u64)>,
    flipped: bool,
    selecting_text: bool,
    mode: Mode,
    dock_anchor: Point,
    dock: Option<(f32, f32)>,
    handle_offset: Option<(f32, f32)>,
    studio: studio::Studio,
    discard: Option<Exit>,
    recording: crate::demo::Options,
    language: crate::ocr::Language,
    prefs: super::options::CaptureOptions,
    ocr_tag: String,
    ocr_baseline: String,
    original: Option<Arc<RenderImage>>,
    copied: bool,
    #[cfg(all(test, feature = "visual-tests"))]
    proof: u32,
    busy: bool,
    ocr_ticket: u64,
    live_session: Option<live::Session>,
    product: Option<Product>,
    product_image: Option<Arc<RenderImage>>,
    expanded: bool,
    review: review::Review,
}

impl Overlay {
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        snap: Snapshot,
        services: Services,
        done: async_channel::Sender<Finish>,
        mode: Mode,
        retry: Option<Box<Retry>>,
    ) -> Self {
        #[cfg(test)]
        services.observe(window, cx, "overlay");
        Theme::watch(window, cx);
        let b = &snap.bitmap;
        let pixels =
            image::RgbaImage::from_raw(b.width, b.height, b.bytes.clone()).expect("BGRA frame");
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut anchor = capture::cursor();
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |w, cx| {
            view.update(cx, |overlay: &mut Overlay, cx| {
                if overlay.product.is_some() && !overlay.closing {
                    overlay.leave(Exit::Close, w, cx);
                    return false;
                }
                overlay.live_session.is_none()
            })
            .unwrap_or(true)
        });
        let mut selection = Selection::new(snap.scene.desktop, anchor);
        let mut editor = Editor::default();
        let mut error = None;
        if let Some(retry) = retry {
            if snap.scene.monitors == retry.monitors
                && snap.scene.desktop.intersection(retry.area) == Some(retry.area)
            {
                selection.chosen = Some(retry.area);
                anchor = Point::new(retry.area.right - 1, retry.area.bottom - 1);
                editor = retry.editor;
            } else {
                error = Some("屏幕布局已变化，请重新框选".into());
            }
        }
        let resumed = selection.chosen.is_some();
        cx.on_release(|view, cx| {
            view.crop.cancel();
            if let Some(p) = view.studio.image.take() {
                cx.drop_image(p, None);
            }
            if let Some(p) = view.original.take() {
                cx.drop_image(p, None);
            }
            if let Some(p) = view.product_image.take() {
                cx.drop_image(p, None);
            }
            if let Some(p) = view.preview.take() {
                cx.drop_image(p.image, None);
            }
            cx.drop_image(view.image.clone(), None);
        })
        .detach();
        let prefs = *cx.global::<super::options::CaptureOptions>();
        Self {
            mask_note: restriction::note(&snap.scene),
            snap: Arc::new(snap),
            crop: crop::Crop::default(),
            image,
            selection,
            loupe: Default::default(),
            focus,
            services,
            done,
            attempted: None,
            resumed,
            error,
            anchor,
            closing: false,
            editor,
            preview: None,
            rendered: None,
            flipped: false,
            selecting_text: false,
            mode,
            dock_anchor: anchor,
            dock: None,
            handle_offset: None,
            studio: Default::default(),
            discard: None,
            ocr_baseline: String::new(),
            recording: crate::demo::Options {
                pointer: prefs.pointer,
                ..Default::default()
            },
            language: match prefs.language {
                1 => crate::ocr::Language::Chinese,
                2 => crate::ocr::Language::English,
                _ => crate::ocr::Language::Auto,
            },
            prefs,
            ocr_tag: String::new(),
            original: None,
            copied: false,
            #[cfg(all(test, feature = "visual-tests"))]
            proof: 0,
            busy: false,
            ocr_ticket: 0,
            live_session: None,
            product: None,
            product_image: None,
            expanded: false,
            review: Default::default(),
        }
    }

    fn map(&self, window: &Window) -> Mapping {
        Mapping {
            desktop: self.snap.scene.desktop,
            scale: window.scale_factor(),
        }
    }
    fn point(&self, window: &Window, p: gpui::Point<gpui::Pixels>) -> Point {
        self.map(window).physical(p.x.into(), p.y.into())
    }

    pub(super) fn select_monitor(&mut self) {
        self.crop.reset();
        self.error = None;
        self.anchor = self.selection.pointer;
        self.selection.chosen = Some(self.snap.scene.monitor(self.anchor));
        self.flipped = false;
        self.resumed = false;
    }

    fn down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.handle_offset.is_some() {
            return;
        }
        self.crop.cancel();
        self.error = None;
        let p = self.point(w, e.position);
        self.selection.pointer = p;
        if self.editor.composing() {
            return;
        }
        if let Some((buffer, origin, font)) = self.editor.writing() {
            if let Ok(layout) = Layout::new(origin, buffer.value(), font)
                && layout.bounds.contains(p)
            {
                self.editor
                    .text_mut()
                    .unwrap()
                    .move_to(layout.index(p), e.modifiers.shift);
                self.selecting_text = true;
            } else {
                self.editor.finish();
            }
            cx.notify();
            return;
        }
        if let Some(r) = self.selection.chosen
            && self.editor.tool != Tool::Select
        {
            if r.contains(p) && !self.snap.scene.covered(r) {
                self.editor.begin(p, w.scale_factor());
                w.focus(&self.focus, cx);
            } else {
                self.editor.tool = Tool::Select;
            }
            cx.notify();
            return;
        }
        self.selection.begin(
            p,
            self.snap.scene.hover(p),
            (5. * w.scale_factor()).round() as i32,
        );
        if self.selection.creating() {
            self.crop.reset();
        }
        cx.notify();
    }

    fn motion(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.studio.grab.is_some() {
            self.move_studio(e, cx);
            return;
        }
        if self.handle_offset.is_some() {
            self.move_dock(e, w, cx);
            return;
        }
        let p = self.point(w, e.position);
        if p == self.selection.pointer {
            return;
        }
        self.selection.motion(p);
        if self.editor.dragging()
            && let Some(r) = self.selection.chosen
        {
            self.editor.extend(r.clamp_boundary(p));
        } else if self.selecting_text
            && let Some((t, at, font)) = self.editor.writing()
            && let Ok(layout) = Layout::new(at, t.value(), font)
        {
            self.editor
                .text_mut()
                .unwrap()
                .move_to(layout.index(p), true);
        }
        cx.notify();
    }

    fn up(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.studio.grab.take().is_some() {
            cx.notify();
            return;
        }
        if self.handle_offset.take().is_some() {
            cx.notify();
            return;
        }
        let p = self.point(w, e.position);
        self.selecting_text = false;
        if self.editor.dragging()
            && let Some(r) = self.selection.chosen
        {
            self.editor.extend(r.clamp_boundary(p));
            self.editor.finish();
            cx.notify();
        } else if self.selection.dragging() {
            let new_area = self.selection.creating();
            let click = self.selection.release(p);
            self.anchor = p;
            if self.mode == Mode::Shot
                && click
                && self.prefs.double
                && e.click_count == 2
                && self.selection.chosen.is_some_and(|r| r.contains(p))
            {
                self.command(Action::Copy, w, cx);
            } else if new_area && !click && self.prefs.auto_crop {
                self.smart_crop(true, cx);
            }
            cx.notify();
        }
    }

    fn right_click(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.editor.cancel_draft() {
            self.selecting_text = false;
        } else if self.editor.tool != Tool::Select {
            self.editor.tool = Tool::Select;
        } else if self.selection.chosen.is_some() {
            self.crop.reset();
            self.selection.reset();
            self.flipped = false;
            self.resumed = false;
        } else {
            self.command(Action::Cancel, w, cx);
        }
        self.error = None;
        cx.notify();
    }

    fn command(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.crop.cancel();
        if action == Action::Cancel {
            if self.busy && self.mode == Mode::Ocr {
                self.ocr_ticket += 1;
                self.busy = false;
                cx.notify();
                return;
            }
            self.closing = true;
            w.remove_window();
            return;
        }
        if self.mode != Mode::Shot || self.busy {
            return;
        }
        if self.selection.dragging() {
            return;
        }
        if self.editor.has_marks() && self.selection.chosen.is_none() {
            self.error = Some("请重新选区，确认标注后再输出".into());
            cx.notify();
            return;
        }
        let owner = native::hwnd(w);
        if !native::aligned(owner, self.snap.scene.desktop) {
            self.error = Some("显示器布局已变化，请按 Esc 后重试".to_string());
            cx.notify();
            return;
        }
        let rect = self
            .selection
            .chosen
            .unwrap_or_else(|| self.snap.scene.hover(self.selection.pointer));

        if self.editor.dragging() || self.editor.composing() {
            return;
        }
        #[cfg(all(test, feature = "visual-tests"))]
        if self.attempted == Some(rect) || !self.snap.composed.is_empty() || self.resumed {
            w.render_to_image()
                .unwrap()
                .save(if self.resumed {
                    ".local/previews/resumed.png"
                } else if self.attempted.is_some() {
                    ".local/previews/empty.png"
                } else {
                    ".local/previews/recovered.png"
                })
                .unwrap();
        }
        #[cfg(all(test, feature = "visual-tests"))]
        if !self.snap.scene.blocked(rect)
            && self
                .snap
                .scene
                .protected
                .iter()
                .any(|w| w.visible.len() > 1)
        {
            w.render_to_image()
                .unwrap()
                .save(".local/previews/occlusion.png")
                .unwrap();
        }
        #[cfg(all(test, feature = "visual-tests"))]
        // A later auto-crop case exports the same card without marks.
        // Keep the annotated frame paired with its own PNG for the pixel comparison.
        if (rect == super::sample::CARD && self.editor.has_marks()) || self.snap.scene.blocked(rect)
        {
            w.render_to_image()
                .unwrap()
                .save(if rect == super::sample::CARD {
                    ".local/previews/selection.png"
                } else {
                    if self.snap.scene.covered(rect) {
                        ".local/previews/protected.png"
                    } else {
                        ".local/previews/partial.png"
                    }
                })
                .unwrap();
        }
        if self.snap.scene.covered(rect) {
            self.selection.chosen = Some(rect);
            self.error = None;
            cx.notify();
            return;
        }
        self.editor.finish();
        let result = annotation::compose(&self.snap, &self.editor, rect).and_then(|bitmap| {
            (self.services.publish)(owner, action, std::borrow::Cow::Owned(bitmap))
        });
        match result {
            Ok(Some(message)) => {
                self.closing = true;
                let message = if self.snap.scene.blocked(rect) {
                    if action == Action::Save {
                        "已保存 PNG，受限窗口未截取"
                    } else {
                        "已复制图片，受限窗口未截取"
                    }
                } else {
                    message
                };
                let _ = self.done.try_send(Finish::Message(message));
                w.remove_window();
            }
            Ok(None) => self.error = None,
            Err(err) => self.error = Some(err.to_string()),
        }
        cx.notify();
    }

    fn refresh_patch(&mut self, selection: Option<Rect>, w: &mut Window) {
        let key = selection
            .filter(|_| self.editor.has_marks())
            .map(|r| (r, self.editor.revision));
        if key == self.rendered {
            return;
        }
        self.rendered = key;
        if let Some(p) = self.preview.take() {
            let _ = w.drop_image(p.image);
        }
        let Some((rect, _)) = key else {
            return;
        };
        let result = annotation::preview_bounds(&self.editor, rect).and_then(|region| {
            let Some(region) = region else {
                return Ok(None);
            };
            let b = annotation::patch(&self.snap, &self.editor, region)?;
            let pixels =
                image::RgbaImage::from_raw(b.width, b.height, b.bytes).expect("BGRA patch");
            let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
            Ok(Some(Preview {
                rect: region,
                image,
            }))
        });
        match result {
            Ok(p) => self.preview = p,
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

fn at(x: f32, y: f32, width: f32, height: f32) -> Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(width.max(0.)))
        .h(px(height.max(0.)))
}

fn cursor(hit: Hit) -> CursorStyle {
    match hit {
        Hit::New => CursorStyle::Crosshair,
        Hit::Move => CursorStyle::OpenHand,
        Hit::Resize(0, _) => CursorStyle::ResizeUpDown,
        Hit::Resize(_, 0) => CursorStyle::ResizeLeftRight,
        Hit::Resize(x, y) if x == y => CursorStyle::ResizeUpLeftDownRight,
        Hit::Resize(_, _) => CursorStyle::ResizeUpRightDownLeft,
    }
}

impl Render for Overlay {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(all(test, feature = "visual-tests"))]
        if self.proof > 0 {
            return self.render_proof(w, cx);
        }
        if matches!(self.product, Some(Product::Video(_))) {
            return self.render_review(w, cx);
        }
        if self.product.is_some() {
            return self.render_product(w, cx);
        }
        self.refresh_patch(
            self.selection
                .chosen
                .filter(|r| self.mode == Mode::Shot && !self.snap.scene.covered(*r)),
            w,
        );
        let colors = palette(cx);
        if self.mode == Mode::Video && self.studio.drawer == studio::Drawer::Effects && !self.busy {
            self.rehearse(w, colors);
        }
        let m = self.map(w);
        let scene = &self.snap.scene;
        let p = self.selection.pointer;
        let r = self.selection.chosen.unwrap_or_else(|| scene.hover(p));
        let dragging = self.selection.dragging() || self.editor.dragging();
        let committed = self.selection.chosen.is_some() && !dragging;
        let restricted = scene.blocked(r);
        let blocked = if self.mode == Mode::Shot {
            scene.covered(r)
        } else {
            restricted && self.mode != Mode::Video
        };
        let color = if restricted { RED } else { ACCENT };
        let (l, t, rr, b) = (m.x(r.x), m.y(r.y), m.x(r.right), m.y(r.bottom));
        let (width, height) = (m.x(scene.desktop.right), m.y(scene.desktop.bottom));
        let anchor = if committed { self.anchor } else { p };
        let bar = Bar::place(scene, m, r, anchor, self.flipped, self.mode);
        let (ty, lx, ly) = (bar.y, bar.label_x, bar.label_y);
        let hit = self.selection.hit(p, (5. * m.scale).round() as i32);
        let mut root = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(colors.base))
            .font(ui_font())
            .text_size(px(14.))
            .line_height(px(21.))
            .track_focus(&self.focus)
            .cursor(match self.editor.tool {
                Tool::Select => cursor(hit),
                Tool::Text => CursorStyle::IBeam,
                _ => CursorStyle::Crosshair,
            })
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(Self::motion))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, w, cx| this.right_click(w, cx)),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::up))
            .child(
                img(self.image.clone())
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(width))
                    .h(px(height))
                    .object_fit(ObjectFit::Fill),
            );
        if let Some(p) = &self.preview {
            let a = p.rect;
            root = root.child(
                img(p.image.clone())
                    .absolute()
                    .left(px(m.x(a.x)))
                    .top(px(m.y(a.y)))
                    .w(px(a.width() as f32 / m.scale))
                    .h(px(a.height() as f32 / m.scale))
                    .object_fit(ObjectFit::Fill),
            );
        }
        root = root.children(restriction::badges(scene, m, &self.mask_note, colors));
        for shade in [
            at(0., 0., width, t),
            at(0., b, width, height - b),
            at(0., t, l, b - t),
            at(rr, t, width - rr, b - t),
        ] {
            root = root.child(shade.bg(rgba(0x10142d96)));
        }
        // Keep a dark keyline outside the crop so the mint edge also reads on white.
        root = root
            .child(
                at(l - 1., t - 1., rr - l + 2., b - t + 2.)
                    .border_1()
                    .border_color(rgba(0x10142d80)),
            )
            .child(at(l, t, rr - l, b - t).border_2().border_color(rgb(color)));
        // Only the UI draws the drag outline. The mosaic pixels stay export-ready.
        if self.mode == Mode::Shot
            && let Some(area) = self.editor.mosaic_draft(r)
        {
            let outline = || {
                at(
                    m.x(area.x) - 1.,
                    m.y(area.y) - 1.,
                    area.width() as f32 / m.scale + 2.,
                    area.height() as f32 / m.scale + 2.,
                )
                .border_2()
            };
            root = root
                .child(outline().border_color(rgb(0x102631)))
                .child(outline().border_dashed().border_color(rgb(ACCENT)));
        }
        if self.selection.chosen.is_some() && self.editor.tool == Tool::Select {
            for (dx, x) in [(-1, l), (0, (l + rr) / 2.), (1, rr)] {
                for (dy, y) in [(-1, t), (0, (t + b) / 2.), (1, b)] {
                    if (dx, dy) == (0, 0) {
                        continue;
                    }
                    let active = hit == Hit::Resize(dx, dy);
                    let radius = if active { 5. } else { 4. };
                    root = root.child(
                        at(x - radius, y - radius, radius * 2., radius * 2.)
                            .rounded(px(2.5))
                            .bg(rgb(if active { color } else { 0xffffff }))
                            .border_1()
                            .border_color(rgb(if restricted { 0x92362b } else { 0x137762 })),
                    );
                }
            }
        }
        let label = format!("{} × {} px", r.width(), r.height());
        root = root.child(
            div()
                .id("selection-size")
                .role(gpui::Role::Label)
                .aria_label(label.clone())
                .when(
                    committed && self.mode == Mode::Shot && self.editor.tool == Tool::Select,
                    |s| {
                        s.aria_description(
                            "方向键移动，Ctrl + 方向键调整大小，按住 Shift 每次调整 10 像素",
                        )
                    },
                )
                .absolute()
                .left(px(lx))
                .top(px(ly))
                .rounded(px(7.))
                .px(px(10.))
                .h(px(27.))
                .flex()
                .items_center()
                .gap(px(7.))
                .bg(rgb(colors.panel))
                .shadow_sm()
                .text_color(rgb(colors.text))
                .font_family("Segoe UI")
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().size(px(6.)).rounded_full().bg(rgb(if restricted {
                    colors.error
                } else {
                    colors.success
                })))
                .child(label),
        );

        if committed && self.mode == Mode::Shot {
            root = self.text_overlay(root, r, m, cx);
            root = root.child(self.toolbar(&bar, blocked, cx));
            if self.editor.tool != Tool::Select && !blocked && !self.busy {
                root = root.child(self.options(&bar, cx));
            }
        } else if committed {
            root = root.child(self.mode_actions(&bar, blocked, m, cx));
        }
        let saved = self.mode != Mode::Shot && self.editor.has_marks();
        let guide = if committed && self.error.is_none() {
            self.guidance(m, r, &bar, cx)
        } else {
            None
        };
        let compact_notice = if restricted && !committed && !dragging {
            restriction::hover_note(scene, p, m.scale, &self.mask_note)
        } else {
            None
        };
        let warning = self
            .error
            .as_deref()
            .or(compact_notice.as_deref())
            .or(restricted.then_some(match self.mode {
                Mode::Shot if blocked => "P2 · 整个选区受保护，请调整范围",
                Mode::Shot => "P1 · 受限窗口未截取，只输出其余画面",
                Mode::Video => "受限窗口不会录入，移出后自动恢复",
                _ => "请避开受保护区域后重试",
            }));
        let mut notice_bounds = None;
        if let Some((guide, bounds)) = guide {
            notice_bounds = Some(bounds);
            root = root.child(guide);
        } else if warning.is_some() || ((!committed || saved) && !dragging) {
            let screen = scene.monitor(anchor);
            let center = (m.x(screen.x) + m.x(screen.right)) * 0.5;
            let top = m.y(screen.y) + 72.;
            let width = if warning.is_some() { 340. } else { 322. };
            let mut y = top;
            if ((ty - y).abs() < 52. && committed) || (!committed && (m.y(p.y) - y).abs() < 58.) {
                y = m.y(screen.bottom) - 66.;
            }
            let notice = warning
                .or(saved.then_some("标注已保留，切回截图可继续编辑"))
                .unwrap_or(match self.mode {
                    Mode::Shot => "单击选窗口  ·  拖动框选  ·  Esc 取消",
                    Mode::Video => "框选录屏范围，点击开始后录制画面",
                    Mode::Scroll => "框选滚动内容，请避开固定标题和侧栏",
                    Mode::Ocr => "框选文字，在本机提取中文或英文",
                });
            let x = center - width / 2.;
            notice_bounds = Some(gpui::Bounds::new(gpui::point(x, y), gpui::size(width, 40.)));
            root = root.child(
                at(x, y, width, 40.)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(9.))
                    .text_size(px(14.))
                    .text_color(rgb(colors.text))
                    .bg(rgb(colors.panel))
                    .rounded(px(12.))
                    .shadow_md()
                    .child(if warning.is_some() {
                        icon(Icon::Shield, 17., colors.warning)
                    } else {
                        icon(Icon::Move, 17., colors.accent)
                    })
                    .child(
                        div()
                            .max_w(px(width - 54.))
                            .truncate()
                            .child(notice.to_string()),
                    ),
            );
        }
        if !dragging {
            root = root.child(self.mode_strip(m, cx));
        }
        if self.mode == Mode::Shot && !self.closing && !self.busy && self.editor.writing().is_none()
        {
            root = root
                .key_context("Loupe")
                .on_action(cx.listener(|this, _: &ToggleColorFormat, _, cx| {
                    this.loupe.toggle();
                    cx.notify();
                }))
                .child(self.loupe_panel(m, &bar, notice_bounds));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_corner_selection_on_narrow_high_dpi_screen() {
        let screen = Rect::new(-880, -440, 0, 640);
        let scene = Scene::new(screen, vec![screen], vec![]);
        let m = Mapping {
            desktop: screen,
            scale: 2.,
        };
        for area in [
            Rect::new(-880, -440, -877, -435),
            Rect::new(-6, 637, 0, 640),
        ] {
            for flip in [false, true] {
                let bar = Bar::place(
                    &scene,
                    m,
                    area,
                    Point::new(area.x, area.y),
                    flip,
                    Mode::Shot,
                );
                let (first, last) = bar.occupied(true);
                assert!(screen.contains(m.physical(bar.x, first)));
                assert!(screen.contains(m.physical(bar.x + bar.width, last)));
                assert!(screen.contains(m.physical(bar.label_x, bar.label_y)));
            }
        }
    }
    #[test]
    fn toolbar_stays_on_display_at_end_of_cross_monitor_drag() {
        let left = Rect::new(-1920, -240, 0, 840);
        let right = Rect::new(0, 0, 2560, 1440);
        let desk = Rect::new(-1920, -240, 2560, 1440);
        let scene = Scene::new(desk, vec![left, right], vec![]);
        for scale in [1., 1.25, 1.5, 2.] {
            let m = Mapping {
                desktop: desk,
                scale,
            };
            for (monitor, anchor) in [(left, Point::new(-200, 800)), (right, Point::new(300, 50))] {
                for r in [desk, Rect::new(-210, 40, 310, 810)] {
                    let Bar {
                        x,
                        y,
                        width,
                        height,
                        ..
                    } = Bar::place(&scene, m, r, anchor, false, Mode::Shot);
                    assert!(monitor.contains(m.physical(x, y)));
                    assert!(monitor.contains(m.physical(x + width, y + height)));
                }
            }
        }
    }
}
